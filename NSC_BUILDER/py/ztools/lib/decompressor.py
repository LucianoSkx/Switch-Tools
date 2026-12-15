import sys
import zstandard
from Crypto.Cipher import AES
from Crypto.Util import Counter
import Fs.Nsp as Nsp
import Fs.Xci as Xci
import sq_tools
import Hex
import nsz2nsp
from binascii import hexlify as hx, unhexlify as uhx

if __name__ == '__main__' and len(sys.argv) < 3:
	print('usage: decompress.py input.ncz output.nca')

def readInt64(f, byteorder='little', signed = False):
		return int.from_bytes(f.read(8), byteorder=byteorder, signed=signed)

def readInt128(f, byteorder='little', signed = False):
	return int.from_bytes(f.read(16), byteorder=byteorder, signed=signed)

class AESCTR:
	def __init__(self, key, nonce, offset = 0):
		self.key = key
		self.nonce = nonce
		self.seek(offset)

	def encrypt(self, data, ctr=None):
		if ctr is None:
			ctr = self.ctr
		return self.aes.encrypt(data)

	def decrypt(self, data, ctr=None):
		return self.encrypt(data, ctr)

	def seek(self, offset):
		self.ctr = Counter.new(64, prefix=self.nonce[0:8], initial_value=(offset >> 4))
		self.aes = AES.new(self.key, AES.MODE_CTR, counter=self.ctr)
		
class Section:
	def __init__(self, f):
		self.f = f
		self.offset = readInt64(f)
		self.size = readInt64(f)
		self.cryptoType = readInt64(f)
		readInt64(f) # padding
		self.cryptoKey = f.read(16)
		self.cryptoCounter = f.read(16)
		
def decompress_ncz(input,output):
	import os
	with open(input,'rb') as f:
		info = nsz2nsp.parse_ncz(f,0,os.path.getsize(input))
		with open(output,'w+b') as o:
			nsz2nsp.decompress_ncz(f,0,info,o)

def decompress_nsz(input,output,buffer = 65536,delta=False,xml_gen=False):
	if not delta and not xml_gen:
		nsz2nsp.convert(input,output)
		return
	f = Nsp(input, 'r+b')
	f.decompress_direct(output,buffer,delta,xml_gen)
	f.flush()
	f.close()

def decompress_xcz(input,output,buffer = 65536):
	f = Xci(input)
	f.decompress_direct(output,buffer)
	f.flush()
	f.close()	

def verify_nsz(input,buffer = 65536):	
	f = Nsp(input, 'r+b')
	f.verify_nsz(buffer)
	f.flush()
	f.close()
	
def nsz_hasher(input,buffer = 65536):	
	f = Nsp(input, 'r+b')
	f.nsz_hasher(buffer)
	f.flush()
	f.close()	
	