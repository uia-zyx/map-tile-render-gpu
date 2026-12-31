import unittest
import struct
from tune_worker import decode_packet
from tune_import_layout import eq_home,eq_bounds
from bench import tile_bbox, overlap
from tune import rowbinary_strings, read_varuint, home_cell, partition_policy, morton


def encode_length(n):
    b=bytearray()
    while n>=128:b.append((n&127)|128);n>>=7
    b.append(n)
    return bytes(b)


def row(*fields):
    return b"".join(encode_length(len(f))+f for f in fields)


class TuneTests(unittest.TestCase):
    def test_rowbinary_roundtrip(self):
        blob=bytes(range(256))*10
        payload=row(b"node1",b'{"tag":"value"}',blob)+row(b"way2","é".encode(),b"\x00\xff")
        self.assertEqual(rowbinary_strings(payload),[("node1",'{"tag":"value"}',blob),("way2","é",b"\x00\xff")])
        self.assertEqual(rowbinary_strings(b""),[])
    def test_rowbinary_malformed_bounds(self):
        for bad in (b"\x80",b"\xff"*10,b"\x00\x01",b"\x05a"):
            with self.assertRaises(ValueError):rowbinary_strings(bad)
        with self.assertRaises(ValueError):rowbinary_strings(row(b"x",b"y",b"z"),max_rows=0)
        with self.assertRaises(ValueError):rowbinary_strings(row(b"x",b"yz",b"z"),max_field=1)
    def test_covering_home(self):
        z,x,y=map(int,home_cell((-.01,-.01,.01,.01),16,"covering").split("_"))
        self.assertEqual((z,x,y),(0,0,0))
        b=(7.43,43.74,7.43001,43.74001)
        z,x,y=map(int,home_cell(b,16,"covering").split("_"))
        extent=tile_bbox(z,x,y)
        self.assertLessEqual(extent[0],b[0]);self.assertLessEqual(extent[1],b[1])
        self.assertGreaterEqual(extent[2],b[2]);self.assertGreaterEqual(extent[3],b[3])
    def test_partition_once_and_envelope(self):
        rows=[{"id":"a","b":(-1.,-1.,2.,2.)},{"id":"b","b":(1.,1.,3.,3.)}]
        g=partition_policy(rows,16,"covering")
        self.assertEqual(sorted(r["id"] for _,items in g.values() for r in items),["a","b"])
        for bounds,items in g.values():
            self.assertTrue(all(overlap(bounds,r["b"]) for r in items))
        self.assertEqual(len({morton(x,y) for x in range(10) for y in range(10)}),100)

    def test_worker_frame(self):
        def field(v):return struct.pack("<I",len(v))+v
        packet=b"\x00"+struct.pack("<I",1)+field(b"id")+field(b"\x00\xff")+field(b"{}")
        self.assertEqual(decode_packet(packet),[("id","{}",b"\x00\xff")])
        for bad in (packet[:-1],packet+b"x",b"\x01schema",b"\x00"+struct.pack("<I",20001)):
            with self.assertRaises(ValueError):decode_packet(bad)
    def test_importer_equirect_home(self):
        for b in ((-.01,-.01,.01,.01),(7.43,43.74,7.43001,43.74001),(-180,-90,180,90)):
            z,x,y=eq_home(b,16);bounds=eq_bounds(z,x,y)
            self.assertLessEqual(bounds[0],b[0]);self.assertLessEqual(bounds[1],b[1])
            self.assertGreaterEqual(bounds[2],b[2]);self.assertGreaterEqual(bounds[3],b[3])

if __name__=="__main__":unittest.main()
