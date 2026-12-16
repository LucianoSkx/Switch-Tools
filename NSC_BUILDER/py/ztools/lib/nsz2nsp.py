"""NSZ -> NSP conversion.

Ported from the observed behavior of NSWTL NSZ converter 1.3.1:
NCZ containers (NCZSECTN sections + optional NCZBLOCK block table), zstd
blocks, AES-CTR for encrypted sections, and a PFS0 rebuild where every
.ncz entry becomes .nca. The output is written to a temporary file and
published with os.replace().
"""

import os
import shutil
import struct
import tempfile

import zstandard
from Crypto.Cipher import AES
from Crypto.Util import Counter

NCA_HEADER_SIZE = 0x4000
PFS0_MAGIC = b'PFS0'
NCZSECTN_MAGIC = b'NCZSECTN'
NCZBLOCK_MAGIC = b'NCZBLOCK'
MAX_SECTIONS = 0x100000
MAX_PFS0_TABLE = 0x4000000
MIN_BLOCK_EXPONENT = 14
MAX_BLOCK_EXPONENT = 32
CHUNK = 0x100000


class NszError(Exception):
	pass


def _read_exact(f, n, what):
	data = f.read(n)
	if len(data) != n:
		raise NszError('truncated input: missing %s' % what)
	return data


class _BoundedReader:
	"""Limits a file object to a byte range so zstd cannot read into the next NSP entry."""

	def __init__(self, f, length):
		self.f = f
		self.left = length

	def read(self, n=-1):
		if self.left <= 0:
			return b''
		if n < 0 or n > self.left:
			n = self.left
		data = self.f.read(n)
		self.left -= len(data)
		return data


class Section:
	__slots__ = ('offset', 'size', 'crypto_type', 'key', 'counter')


class NczInfo:
	__slots__ = ('sections', 'block_size', 'block_count', 'block_sizes', 'data_start', 'data_size', 'body_end')


def parse_ncz(f, base, size):
	"""Validate the NCZ at [base, base+size) and return its layout."""
	if size < NCA_HEADER_SIZE + 0x10:
		raise NszError('the NCZ is too small')
	info = NczInfo()
	info.sections = []
	body_end = 0
	f.seek(base + NCA_HEADER_SIZE)
	if _read_exact(f, 8, 'NCZ magic') != NCZSECTN_MAGIC:
		raise NszError('the NCA is not a valid NCZ (bad NCZSECTN magic)')
	count = struct.unpack('<Q', _read_exact(f, 8, 'NCZ section count'))[0]
	if count == 0 or count > MAX_SECTIONS or count * 0x40 > size - 0x4010:
		raise NszError('invalid NCZ section count')
	for _ in range(count):
		raw = _read_exact(f, 0x40, 'NCZ section')
		s = Section()
		s.offset, s.size, s.crypto_type = struct.unpack_from('<QQQ', raw, 0)
		s.key = raw[0x20:0x30]
		s.counter = raw[0x30:0x40]
		if s.size == 0:
			raise NszError('NCZ section with zero size')
		if s.offset + s.size < s.size:
			raise NszError('NCZ section outside the file')
		if body_end and s.offset != body_end:
			raise NszError('NCZ sections are not contiguous')
		if s.crypto_type not in (1, 3, 4):
			raise NszError('unknown NCZ crypto type %d' % s.crypto_type)
		info.sections.append(s)
		body_end = s.offset + s.size
	if body_end < NCA_HEADER_SIZE + 1:
		raise NszError('NCZ has no body')

	info.body_end = body_end
	info.block_size = 0
	info.block_count = 0
	info.block_sizes = None
	table_end = base + 0x4010 + count * 0x40
	info.data_start = table_end
	if base + size - table_end >= 8:
		f.seek(table_end)
		if f.read(8) == NCZBLOCK_MAGIC:
			f.seek(table_end)
			hdr = _read_exact(f, 0x18, 'NCZ block header')
			exponent = hdr[11]
			block_count = struct.unpack_from('<I', hdr, 0x0c)[0]
			decompressed = struct.unpack_from('<Q', hdr, 0x10)[0]
			if hdr[8] != 2 or hdr[9] != 1:
				raise NszError('unsupported NCZ block version %d.%d' % (hdr[8], hdr[9]))
			if not MIN_BLOCK_EXPONENT <= exponent <= MAX_BLOCK_EXPONENT:
				raise NszError('invalid NCZ block size exponent %d' % exponent)
			block_size = 1 << exponent
			if decompressed != body_end - NCA_HEADER_SIZE:
				raise NszError('NCZ block header does not match the sections')
			if block_count != (decompressed + block_size - 1) // block_size:
				raise NszError('invalid NCZ block count')
			table = table_end + 0x18
			if block_count * 4 > base + size - table:
				raise NszError('NCZ block table outside the file')
			f.seek(table)
			sizes = struct.unpack('<%dI' % block_count, _read_exact(f, block_count * 4, 'NCZ block table'))
			# A compressed block may be larger than its payload (incompressible
			# data), so only a zero size is invalid.
			if 0 in sizes:
				raise NszError('invalid NCZ block size')
			total = sum(sizes)
			info.block_size = block_size
			info.block_count = block_count
			info.block_sizes = sizes
			info.data_start = table + block_count * 4
			if total != base + size - info.data_start:
				raise NszError('NCZ block sizes do not match the data')
	info.data_size = base + size - info.data_start
	return info


def _is_zstd_frame(magic4):
	return magic4 == b'\x28\xb5\x2f\xfd' or (
		len(magic4) == 4 and 0x50 <= magic4[0] <= 0x5F and magic4[1:4] == b'\x2a\x4d\x18'
	)


def _raw_zstd_frame(data):
	# Wrap stored-raw block bytes in a valid single-segment zstd frame so
	# stream readers downstream see one continuous decompressed stream.
	out = bytearray(b'\x28\xb5\x2f\xfd\xa0')
	out += struct.pack('<I', len(data))
	for off in range(0, len(data), 0x20000):
		chunk = data[off:off + 0x20000]
		last = 1 if off + len(chunk) >= len(data) else 0
		out += struct.pack('<I', last | (len(chunk) << 3))[:3]
		out += chunk
	return bytes(out)


class BlockReader:
	"""Yields zstd frames for NCZBLOCK data; raw-stored blocks are re-framed.

	Inline decoders stream decompressed sections from a zstd reader, but a
	block whose compressed size equals its decompressed size is stored raw
	(no frame) in real NCZ files.
	"""

	def __init__(self, f, sizes, block_size, decompressed):
		self.f = f
		self.sizes = sizes
		self.block_size = block_size
		self.left = decompressed
		self.buf = b''
		self.pos = 0

	def _fill(self):
		if self.pos >= len(self.sizes) or self.left <= 0:
			return False
		bs = self.sizes[self.pos]
		expected = min(self.block_size, self.left)
		raw = _read_exact(self.f, bs, 'NCZ block')
		if _is_zstd_frame(raw[:4]):
			self.buf += raw
		elif bs == expected:
			self.buf += _raw_zstd_frame(raw)
		else:
			raise NszError('invalid NCZ block %d' % self.pos)
		self.pos += 1
		self.left -= expected
		return True

	def read(self, n=-1):
		if n is None or n < 0:
			while self._fill():
				pass
			data, self.buf = self.buf, b''
			return data
		while len(self.buf) < n and self._fill():
			pass
		data, self.buf = self.buf[:n], self.buf[n:]
		return data

	def read1(self, n=-1):
		return self.read(n)

	def readable(self):
		return True


def skip_blocks(f):
	"""Return a reader over the NCZ block data (or f itself when unblocked).

	Reads past the optional NCZBLOCK header/table; raw-stored blocks (whose
	compressed size equals their decompressed size) are re-framed so callers
	can stream decompressed bytes uniformly.
	"""
	pos = f.tell()
	if f.read(8) != NCZBLOCK_MAGIC:
		f.seek(pos)
		return f
	hdr = _read_exact(f, 0x10, 'NCZ block header')
	if hdr[0] != 2 or hdr[1] != 1 or not MIN_BLOCK_EXPONENT <= hdr[3] <= MAX_BLOCK_EXPONENT:
		raise NszError('unsupported NCZ block header')
	count = struct.unpack_from('<I', hdr, 4)[0]
	if count == 0 or count > MAX_SECTIONS:
		raise NszError('invalid NCZ block count')
	decompressed = struct.unpack_from('<Q', hdr, 8)[0]
	sizes = struct.unpack('<%dI' % count, _read_exact(f, count * 4, 'NCZ block table'))
	return BlockReader(f, sizes, 1 << hdr[3], decompressed)


def _aes_ctr(key, counter, offset):
	ctr = Counter.new(64, prefix=counter[0:8], initial_value=offset >> 4)
	return AES.new(key, AES.MODE_CTR, counter=ctr)


def decompress_ncz(f_in, base, info, out):
	"""Write the NCA behind the NCZ to out (a binary file object)."""
	nca_start = out.tell()
	f_in.seek(base)
	out.write(_read_exact(f_in, NCA_HEADER_SIZE, 'NCA header'))
	f_in.seek(info.data_start)
	expected = info.body_end - NCA_HEADER_SIZE
	if info.block_sizes is not None:
		# Per-block: frames decompress, blocks stored raw (compressed size ==
		# decompressed size) are copied verbatim.
		remaining = expected
		for i, bs in enumerate(info.block_sizes):
			block_start = f_in.tell()
			magic = _read_exact(f_in, 4, 'NCZ block')
			f_in.seek(block_start)
			want = min(info.block_size, remaining)
			if _is_zstd_frame(magic):
				reader = zstandard.ZstdDecompressor().stream_reader(_BoundedReader(f_in, bs))
				got = 0
				while got < want:
					chunk = reader.read(min(CHUNK, want - got))
					if not chunk:
						raise NszError('truncated NCZ data')
					out.write(chunk)
					got += len(chunk)
				if got != want:
					raise NszError('invalid NCZ block %d' % i)
			elif bs == want:
				left = bs
				while left:
					chunk = _read_exact(f_in, min(CHUNK, left), 'NCZ block')
					out.write(chunk)
					left -= len(chunk)
			else:
				raise NszError('invalid NCZ block %d' % i)
			remaining -= want
			f_in.seek(block_start + bs)
		if remaining != 0:
			raise NszError('NCZ block sizes do not match the sections')
	else:
		reader = zstandard.ZstdDecompressor().stream_reader(_BoundedReader(f_in, info.data_size))
		written = 0
		while written < expected:
			chunk = reader.read(min(CHUNK, expected - written))
			if not chunk:
				raise NszError('truncated NCZ data')
			out.write(chunk)
			written += len(chunk)
	# Sections are contiguous from the NCA body; decrypt the encrypted ones in place.
	for s in info.sections:
		if s.crypto_type == 1:
			continue
		end = s.offset + s.size
		pos = s.offset
		while pos < end:
			n = min(CHUNK, end - pos)
			out.seek(nca_start + pos)
			data = out.read(n)
			if len(data) != n:
				raise NszError('truncated NCA body')
			out.seek(nca_start + pos)
			out.write(_aes_ctr(s.key, s.counter, pos).encrypt(data))
			pos += n
	out.seek(nca_start + info.body_end)


def parse_pfs0(f):
	"""Validate an NSP and return (entries, file_size); entries are [name, offset, size]."""
	f.seek(0, os.SEEK_END)
	file_size = f.tell()
	f.seek(0)
	magic, count, string_size = struct.unpack('<4sII4x', _read_exact(f, 0x10, 'PFS0 header'))
	if magic != PFS0_MAGIC:
		raise NszError('the input is not an NSP/NSZ (bad PFS0 magic)')
	if count == 0:
		raise NszError('the NSP contains no files')
	table_end = 0x10 + count * 0x18
	if table_end + string_size > file_size or table_end + string_size > MAX_PFS0_TABLE:
		raise NszError('invalid PFS0 header')
	table = _read_exact(f, count * 0x18, 'PFS0 file table')
	names = _read_exact(f, string_size, 'PFS0 name table')
	data_start = table_end + string_size
	entries = []
	for i in range(count):
		offset, size, name_off, _ = struct.unpack_from('<QQII', table, i * 0x18)
		if name_off >= string_size:
			raise NszError('invalid PFS0 name offset')
		name_end = names.find(b'\0', name_off)
		if name_end < 0:
			raise NszError('unterminated PFS0 name')
		name = names[name_off:name_end].decode('utf-8', 'surrogateescape')
		if not name:
			raise NszError('empty PFS0 name')
		if offset + size > file_size - data_start:
			raise NszError('PFS0 entry outside the file: %s' % name)
		entries.append([name, data_start + offset, size])
	return entries, file_size


def _nca_name(name):
	suffix = name[-3:]
	return name[:-3] + suffix.replace('z', 'a').replace('Z', 'A')


def _pfs0_layout(entries):
	names = b''
	table = b''
	offset = 0
	for name, size in entries:
		raw = name.encode('utf-8', 'surrogateescape')
		table += struct.pack('<QQII', offset, size, len(names), 0)
		names += raw + b'\0'
		offset += size
	return struct.pack('<4sII4x', PFS0_MAGIC, len(entries), len(names)) + table + names


def convert(in_path, out_path):
	"""Convert the NSZ at in_path into an NSP at out_path."""
	if os.path.exists(out_path) and os.path.samefile(in_path, out_path):
		raise NszError('input and output refer to the same file')
	with open(in_path, 'rb') as f_in:
		entries, _ = parse_pfs0(f_in)
		plan = []
		total = 0
		for name, offset, size in entries:
			if name.lower().endswith('.ncz'):
				info = parse_ncz(f_in, offset, size)
				out_name = _nca_name(name)
				out_size = info.body_end
			else:
				info = None
				out_name = name
				out_size = size
			plan.append((out_name, offset, size, out_size, info))
			total += out_size
		header = _pfs0_layout([(n, s) for n, _, _, s, _ in plan])
		out_dir = os.path.dirname(os.path.abspath(out_path))
		if shutil.disk_usage(out_dir).free < len(header) + total:
			raise NszError('not enough free space for the NSP')
		fd, tmp = tempfile.mkstemp(prefix=os.path.basename(out_path) + '.', suffix='.tmp', dir=out_dir)
		# mkstemp creates 0600; the published NSP must follow the umask like any other output.
		mask = os.umask(0)
		os.umask(mask)
		os.chmod(tmp, 0o666 & ~mask)
		try:
			with os.fdopen(fd, 'w+b') as out:
				out.write(header)
				for out_name, offset, size, out_size, info in plan:
					if info is None:
						f_in.seek(offset)
						left = size
						while left:
							chunk = f_in.read(min(CHUNK, left))
							if not chunk:
								raise NszError('truncated input: missing file data')
							out.write(chunk)
							left -= len(chunk)
					else:
						decompress_ncz(f_in, offset, info, out)
				out.flush()
				os.fsync(out.fileno())
			if os.path.getsize(tmp) != len(header) + total:
				raise NszError('the completed NSP has the wrong size')
			os.replace(tmp, out_path)
		except BaseException:
			try:
				os.unlink(tmp)
			except OSError:
				pass
			raise
