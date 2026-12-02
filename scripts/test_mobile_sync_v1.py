"""Offline Android container regressions; no account, network or real chat data."""
import importlib.util
import lzma
import pathlib
import struct
import tempfile
import unittest

spec=importlib.util.spec_from_file_location("v1",pathlib.Path(__file__).with_name("mobile_sync_v1.py"))
v1=importlib.util.module_from_spec(spec)
spec.loader.exec_module(v1)

def container(name,payload):
    name=name.encode()
    return b"ZDB4.0\0"+b"\0"*7+struct.pack(">II",1,len(name))+name+struct.pack(">I",len(payload))+lzma.compress(payload)

class Containers(unittest.TestCase):
    def test_streams_large_payload_and_preserves_exact_bytes(self):
        payload=b"SQLite format 3\0"+bytes(range(256))*1700
        with tempfile.TemporaryDirectory() as tmp:
            p=pathlib.Path(tmp);source=p/"source";source.write_bytes(container("group_123.db",payload))
            self.assertEqual(v1.expand(source,p),["group_123.db"])
            self.assertEqual((p/"0.db").read_bytes(),payload)
    def test_rejects_traversal_before_extraction(self):
        with tempfile.TemporaryDirectory() as tmp:
            p=pathlib.Path(tmp);source=p/"source";source.write_bytes(container("../escape.db",b"abc"))
            with self.assertRaises(ValueError):v1.expand(source,p)
            self.assertFalse((p/"0.db").exists())
    def test_truncated_or_corrupt_xz_cannot_be_accepted(self):
        for suffix in [b"",b"damaged"]:
            with tempfile.TemporaryDirectory() as tmp:
                p=pathlib.Path(tmp);source=p/"source";source.write_bytes(container("1.db",b"chat"*5000)[:-8]+suffix)
                with self.assertRaises((ValueError,lzma.LZMAError,EOFError)):v1.expand(source,p)

if __name__=="__main__":unittest.main()
