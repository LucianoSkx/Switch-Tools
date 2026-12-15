import io
import os
import struct
import sys
import tempfile
import zstandard
from Crypto.Cipher import AES
from Crypto.Util import Counter

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import nsz2nsp

HEADER = b'NCA3' + bytes(0x3ffc)
KEY = bytes(range(16))
CTR = bytes(range(16, 32))


def ctr_cipher(offset):
	return AES.new(KEY, AES.MODE_CTR, counter=Counter.new(64, prefix=CTR[:8], initial_value=offset >> 4))


def make_ncz(body, sections, block_size=None, frames=1):
	"""sections: [(offset, size, crypto_type)]; body is the plaintext NCA body."""
	out = io.BytesIO()
	out.write(HEADER)
	out.write(b'NCZSECTN' + struct.pack('<Q', len(sections)))
	for off, size, ctype in sections:
		key = KEY if ctype != 1 else bytes(16)
		counter = CTR if ctype != 1 else bytes(16)
		out.write(struct.pack('<QQQQ', off, size, ctype, 0) + key + counter)
	if block_size:
		comp = zstandard.ZstdCompressor()
		block = block_size
		nblocks = (len(body) + block - 1) // block
		blobs = [comp.compress(body[i * block:(i + 1) * block]) for i in range(nblocks)]
		out.write(b'NCZBLOCK' + bytes([2, 1, 0, block.bit_length() - 1]) + struct.pack('<IQ', nblocks, len(body)))
		out.write(struct.pack('<%dI' % nblocks, *[len(b) for b in blobs]))
		out.write(b''.join(blobs))
	else:
		comp = zstandard.ZstdCompressor()
		if frames == 1:
			out.write(comp.compress(body))
		else:
			step = (len(body) + frames - 1) // frames
			for i in range(frames):
				out.write(comp.compress(body[i * step:(i + 1) * step]))
	return out.getvalue()


def make_nsp(entries):
	"""entries: [(name, bytes)]"""
	names = b''
	table = b''
	data = b''
	for name, blob in entries:
		table += struct.pack('<QQII', len(data), len(blob), len(names), 0)
		names += name.encode() + b'\0'
		data += blob
	return struct.pack('<4sII4x', b'PFS0', len(entries), len(names)) + table + names + data


def parse_nsp(blob):
	magic, count, st = struct.unpack_from('<4sII4x', blob, 0)
	names = blob[0x10 + count * 0x18:0x10 + count * 0x18 + st]
	data_start = 0x10 + count * 0x18 + st
	out = []
	for i in range(count):
		off, size, no, _ = struct.unpack_from('<QQII', blob, 0x10 + i * 0x18)
		end = names.find(b'\0', no)
		out.append((names[no:end].decode(), blob[data_start + off:data_start + off + size]))
	return out


def run(nsp_blob):
	d = tempfile.mkdtemp()
	src = os.path.join(d, 'in.nsz')
	dst = os.path.join(d, 'out.nsp')
	open(src, 'wb').write(nsp_blob)
	nsz2nsp.convert(src, dst)
	return parse_nsp(open(dst, 'rb').read())


def check(name, cond):
	print(('OK   ' if cond else 'FAIL ') + name)
	if not cond:
		sys.exit(1)


body = os.urandom(0x20000)
sections = [(0x4000, 0x8000, 1), (0xc000, 0x10000, 3), (0x1c000, 0x8000, 4)]
# encrypted sections in the NCZ body are stored encrypted, like a real NSZ
enc_body = bytearray(body)
for off, size, ctype in sections:
	if ctype != 1:
		enc_body[off - 0x4000:off - 0x4000 + size] = ctr_cipher(off).encrypt(bytes(enc_body[off - 0x4000:off - 0x4000 + size]))
enc_body = bytes(enc_body)

ncz_old = make_ncz(enc_body, sections)
ncz_blocks = make_ncz(enc_body, sections, block_size=0x8000)
cnmt = make_ncz(enc_body[:0x4000], [(0x4000, 0x4000, 1)])
nsp = make_nsp([('aaaa.nca', b'plain data'), ('bbbb.ncz', ncz_old), ('cccc.cnmt.ncz', cnmt), ('dddd.tik', b'ticket')])

files = dict(run(nsp))
check('plain entry copied', files['aaaa.nca'] == b'plain data')
check('old-format NCZ converted', files['bbbb.nca'] == HEADER + body)
check('cnmt NCZ converted', files['cccc.cnmt.nca'] == HEADER + enc_body[:0x4000])
check('ticket copied', files['dddd.tik'] == b'ticket')
check('no .ncz left', not any(n.endswith('.ncz') for n in files))

comp_body = (b'abcd1234' * 0x4000)
comp_ncz = make_ncz(comp_body, [(0x4000, len(comp_body), 1)], block_size=0x8000)
files = dict(run(make_nsp([('bbbb.ncz', comp_ncz)])))
check('block-table NCZ converted', files['bbbb.nca'] == HEADER + comp_body)

files = dict(run(make_nsp([('bbbb.ncz', make_ncz(comp_body, [(0x4000, len(comp_body), 1)], block_size=0x4000))])))
check('small-block NCZ converted', files['bbbb.nca'] == HEADER + comp_body)

for label, blob in [
	('bad PFS0 magic', b'NOPE' + nsp[4:]),
	('truncated NCZ', make_nsp([('x.ncz', ncz_old[:0x5000])])),
	('bad NCZ magic', make_nsp([('x.ncz', HEADER + b'XXXX' + ncz_old[0x4004:])])),
	('non-contiguous sections', make_nsp([('x.ncz', make_ncz(body, [(0x4000, 0x100, 1), (0x4200, 0x100, 1)]))])),
]:
	try:
		run(blob)
		check(label + ' rejected', False)
	except nsz2nsp.NszError:
		check(label + ' rejected', True)
