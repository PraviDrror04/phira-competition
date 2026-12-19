#!/usr/bin/env python3
"""Set the Android launcher label using the version-matched binary manifest.
The application ID and compiled Java/resources stay unchanged.
Run only on the unsigned APK before zipalign/apksigner.
"""
import argparse
import struct
import zipfile
from pathlib import Path

LABEL = "Phira-competition沉彩杯定制版"
def unpack(fmt, b, p): return struct.unpack_from("<"+fmt, b, p)
def put(fmt, b, p, *v): struct.pack_into("<"+fmt, b, p, *v)

def label_manifest(data: bytes) -> bytes:
    xml_type, header_size, size = unpack("HHI", data, 0)
    if xml_type != 3 or header_size != 8 or size != len(data):
        raise ValueError("Unexpected Android binary XML")
    chunks=[]; p=8; strings=None; label_index=None; changed=0
    while p<len(data):
        kind,hs,length=unpack("HHI",data,p)
        if length<hs or hs<8 or p+length>len(data):
            raise ValueError("Malformed AXML chunk")
        chunk=bytearray(data[p:p+length])
        if kind==1:
            if strings is not None: raise ValueError("Duplicate string pool")
            count,styles,flags,offset,style_offset=unpack("5I",chunk,8)
            # The checked-in APK template has a plain unsorted UTF-16 pool.
            if hs!=28 or styles!=0 or style_offset!=0 or flags!=0 or offset!=hs+4*count:
                raise ValueError("Unexpected AXML string pool format")
            strings=[]
            for i in range(count):
                start=offset+unpack("I",chunk,hs+i*4)[0]
                n=unpack("H",chunk,start)[0]
                if n&0x8000: raise ValueError("Unexpected extended UTF-16 string")
                strings.append(bytes(chunk[start+2:start+2+n*2]).decode("utf-16-le"))
            label_index=count
            encoded=LABEL.encode("utf-16-le")
            encoded=struct.pack("<H",len(encoded)//2)+encoded+b"\0\0"
            old_data=chunk[offset:]
            chunk=chunk[:offset]+struct.pack("<I",len(old_data))+old_data+encoded
            chunk+=b"\0"*((-len(chunk))%4)
            put("I",chunk,4,len(chunk))
            put("I",chunk,8,count+1)
            put("I",chunk,20,offset+4)
        elif kind==0x102:
            if strings is None or label_index is None: raise ValueError("Missing string pool")
            name=strings[unpack("I",chunk,20)[0]]
            if name=="application":
                attr_start,attr_len,count=unpack("3H",chunk,24)
                if attr_len!=20: raise ValueError("Unexpected attribute structure")
                for i in range(count):
                    start=16+attr_start+i*attr_len
                    ns,key,raw,typed_size,res,typ,value=unpack("IIIHBBI",chunk,start)
                    if strings[key]=="label" and ns!=0xffffffff and strings[ns]=="http://schemas.android.com/apk/res/android":
                        if typed_size!=8: raise ValueError("Invalid application label attribute")
                        put("I",chunk,start+8,label_index)
                        put("BBI",chunk,start+14,0,3,label_index)
                        changed+=1
        chunks.append(chunk);p+=length
    if changed!=1: raise ValueError("Expected exactly one application label")
    output=bytearray(data[:8])+b"".join(chunks)
    put("I",output,4,len(output))
    return bytes(output)

def rename_apk(source: Path,target: Path):
    if source.resolve()==target.resolve(): raise ValueError("Input/output must differ")
    with zipfile.ZipFile(source) as zin, zipfile.ZipFile(target,"w",allowZip64=False) as zout:
        for item in zin.infolist():
            info=item.filename
            if info.upper().startswith("META-INF/") and info.upper().endswith((".MF",".SF",".RSA",".DSA",".EC")):
                continue
            item.extra=b""
            b=zin.read(item)
            if info=="AndroidManifest.xml": b=label_manifest(b)
            zout.writestr(item,b,compress_type=item.compress_type)
    with zipfile.ZipFile(target) as z:
        if z.testzip() or LABEL.encode("utf-16-le") not in z.read("AndroidManifest.xml"):
            raise ValueError("APK label verification failed")

if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input",type=Path); parser.add_argument("output",type=Path)
    args=parser.parse_args();rename_apk(args.input,args.output)
