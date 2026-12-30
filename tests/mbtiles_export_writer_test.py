import gzip, io, json, pathlib, sqlite3, struct, tempfile, unittest, importlib.util
SCRIPT=pathlib.Path(__file__).resolve().parents[1]/'src/server/api/mbtiles_export_writer.py'
spec=importlib.util.spec_from_file_location('mbtiles_export_writer',SCRIPT)
writer=importlib.util.module_from_spec(spec);spec.loader.exec_module(writer)
class MbtilesExportWriterTest(unittest.TestCase):
    def stream(self, data, total=2, limit=1024**2):
        return io.BytesIO(json.dumps(dict(total=total,max_bytes=limit,reserve=1,metadata=dict(format='pbf',scheme='tms'))).encode()+b'\n'+data)
    def test_tms_and_empty_tile(self):
        blob=gzip.compress(b'\x1a\x00') # opaque already validated producer bytes
        frame=struct.pack('>IIII',2,1,1,len(blob))+blob+struct.pack('>IIII',2,2,2,0)
        with tempfile.TemporaryDirectory() as td:
            p=pathlib.Path(td)/'test.mbtiles'
            writer.write_archive(str(p),self.stream(frame))
            with sqlite3.connect(p) as db:
                self.assertEqual(db.execute('SELECT zoom_level,tile_column,tile_row,tile_data FROM tiles').fetchall(),[(2,1,2,blob)])
                self.assertTrue(any(row[2] for row in db.execute('PRAGMA index_list(tiles)')))
    def test_short_and_extra_frames_fail(self):
        with tempfile.TemporaryDirectory() as td:
            for i,data in enumerate((b'',struct.pack('>IIII',1,0,0,0)+b'extra')):
                with self.assertRaises((ValueError,sqlite3.Error)):
                    writer.write_archive(str(pathlib.Path(td)/f'test{i}.mbtiles'),self.stream(data,total=1))
if __name__=='__main__':unittest.main()
