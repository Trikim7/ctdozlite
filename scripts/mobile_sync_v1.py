"""Expand an authenticated Android snapshot to private, bounded temporary SQLite files.
Format follows upstream history_sync.rs; no archive paths are trusted.
"""
import json
import lzma
import pathlib
import struct
import sys
import resource

resource.setrlimit(resource.RLIMIT_AS, (256*1024**2,256*1024**2))
resource.setrlimit(resource.RLIMIT_CPU, (90,90))
MAX_TOTAL=1024*1024**2

def expand(source, destination):
    with open(source,"rb") as f:
        if f.read(7)!=b"ZDB4.0\0":
            raise ValueError("Invalid container")
        f.seek(14)
        def n():
            b=f.read(4)
            if len(b)!=4: raise ValueError("Truncated header")
            return struct.unpack(">I",b)[0]
        count=n()
        if count>4096: raise ValueError("Too many databases")
        entries=[]
        total=0
        for i in range(count):
            length=n()
            if length>256: raise ValueError("Invalid name")
            name=f.read(length).decode("utf-8",errors="strict")
            size=n()
            if name!=pathlib.PurePosixPath(name).name or "\\" in name or not name.endswith(".db"):
                raise ValueError("Invalid database path")
            total+=size
            if size>256*1024**2 or total>MAX_TOTAL: raise ValueError("Snapshot too large")
            entries.append((name,size))
        decoder=lzma.LZMADecompressor(format=lzma.FORMAT_XZ,memlimit=96*1024**2)
        buffer=b""
        generated=0
        def take(length):
            nonlocal buffer,generated
            while len(buffer)<length:
                data=f.read(65536) if decoder.needs_input else b""
                if not data and decoder.needs_input: raise ValueError("Truncated XZ")
                chunk=decoder.decompress(data,max_length=65536)
                generated+=len(chunk)
                if generated>total: raise ValueError("Unexpected payload")
                buffer+=chunk
            out,buffer=buffer[:length],buffer[length:]
            return out
        for i,(name,size) in enumerate(entries):
            # Own numeric output name prevents collisions and directory traversal.
            with open(pathlib.Path(destination)/f"{i}.db","xb") as out:
                while size:
                    data=take(min(size,65536))
                    out.write(data)
                    size-=len(data)
        # Verify the XZ checksum/footer before accepting any database.
        while not decoder.eof:
            data=f.read(65536) if decoder.needs_input else b""
            if not data and decoder.needs_input: raise ValueError("Missing XZ footer")
            if decoder.decompress(data,max_length=65536): raise ValueError("Unexpected payload")
        if buffer: raise ValueError("Unexpected payload")
        return [name for name,_ in entries]

if __name__=="__main__":
    try:
        print(json.dumps(expand(*sys.argv[1:])))
    except Exception:
        print('{"error":"Snapshot Android không hợp lệ hoặc vượt giới hạn"}')
        sys.exit(1)
