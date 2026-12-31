"""Offline unit coverage for region selection/caps/source cache; no network."""
import tempfile
import unittest
from pathlib import Path
import struct,zlib
from regional_sources import (pbf_header_bounds,dem_tiles,bbox_intersection,pbf_url,acquire,sha,building_part_osm_config)

def vi(n):
    out=bytearray()
    while n>127:out.append((n&127)|128);n>>=7
    out.append(n);return bytes(out)
def proto(n,v):
    if isinstance(v,bytes):return vi(n*8+2)+vi(len(v))+v
    return vi(n*8)+vi(v)
def zig(n):return (n<<1) if n>=0 else ((-n)<<1)-1

def fixture(w,s,e,n,history=False):
    bbox=b''.join(proto(i,zig(round(v*1e9))) for i,v in enumerate((w,e,n,s),1))
    raw=proto(1,bbox)+proto(4,b'OsmSchema-V0.6')+proto(4,b'DenseNodes')
    if history:raw+=proto(4,b'HistoricalInformation')
    blob=proto(2,len(raw))+proto(3,zlib.compress(raw));header=proto(1,b'OSMHeader')+proto(3,len(blob))
    return struct.pack('>I',len(header))+header+blob

class RegionalSources(unittest.TestCase):
 def test_header_and_multitile(self):
    with tempfile.TemporaryDirectory() as d:
        p=Path(d)/'region.osm.pbf';p.write_bytes(fixture(-1.1,43.9,0.2,44.1))
        bbox=pbf_header_bounds(p);self.assertEqual(bbox,[-1.1,43.9,.2,44.1]);self.assertEqual(len(dem_tiles(bbox)),6)
        self.assertIn('Copernicus_DSM_COG_10_N43_00_W002_00_DEM',[t[2] for t in dem_tiles(bbox)])
        p.write_bytes(fixture(-1.1,43.9,.2,44.1,True));self.assertRaises(ValueError,pbf_header_bounds,p)
 def test_bound_and_subset(self):
    self.assertRaises(ValueError,dem_tiles,[-180,-85,180,85]);self.assertRaises(ValueError,dem_tiles,[170,-1,-170,1]);self.assertEqual(bbox_intersection([0,0,2,2],[1,1,2,2]),[1,1,2,2]);self.assertEqual(len(dem_tiles([7,43,8,44])),1)
 def test_url_allowlist(self):
    self.assertEqual(pbf_url('https://download.geofabrik.de/europe/monaco-latest.osm.pbf'),'https://download.geofabrik.de/europe/monaco-latest.osm.pbf')
    for u in ['http://download.geofabrik.de/monaco.osm.pbf','https://download.geofabrik.de@localhost/a.osm.pbf','https://localhost/a.osm.pbf','https://download.geofabrik.de/a.osm.pbf?key=secret']:
        self.assertRaises(ValueError,pbf_url,u)
 def test_building_part_osm_config(self):
    stock='[general]\nclosed_ways_are_polygons=building,natural\n[points]\nattributes=name\n'
    custom=building_part_osm_config(stock);self.assertEqual(custom,'[general]\nclosed_ways_are_polygons=building,natural,building:part\n[points]\nattributes=name\n');self.assertEqual(building_part_osm_config(custom),custom)
    self.assertRaises(ValueError,building_part_osm_config,'missing')
 def test_cache_integrity(self):
    with tempfile.TemporaryDirectory() as d:
        root=Path(d);src=root/'local';dst=root/'cache';src.write_bytes(b'actual fixture bytes');ledger={}
        record=acquire(dst,url=None,expected=sha(src),cap=100,local=src,ledger=ledger,key='pbf');self.assertEqual(record['sha256'],sha(src))
        self.assertEqual(acquire(dst,url=None,expected=None,cap=100,local=None,ledger=ledger,key='pbf'),record)
        dst.write_bytes(b'changed source');self.assertRaises(ValueError,acquire,dst,url=None,expected=None,cap=100,local=None,ledger=ledger,key='pbf')
        self.assertEqual(dst.read_bytes(),b'changed source')
if __name__=='__main__':unittest.main()
