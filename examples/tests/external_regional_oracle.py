"""CI-only config copy of the exact imported source as explicit external SQL.
The original generation and database are untouched. Cache/render comparisons
never revive the removed internal vector cache or bypass managed activation.
"""
import json,posixpath,re,sys
from pathlib import Path

def externalize(config,generation):
    assert re.fullmatch('[a-f0-9]{16}',generation)
    sources=config['catalog']['sources'];assert len(sources)==1 and sources[0]['id']=='regional'
    assert all(t['schema']=='map_region_'+generation for t in sources[0]['tables'])
    sources[0]['id']='regional-oracle'
    for tree in config['catalog'].get('trees',[]):
        assert tree['source_id']=='regional';tree['source_id']='regional-oracle'
    for layer in config['layers']:
        if layer.get('source_id')=='regional':layer['source_id']='regional-oracle'
        if layer.get('path'):
            path=posixpath.normpath(posixpath.join('/generations',generation,'style',layer['path']))
            assert path.startswith('/generations/'+generation+'/'),path
            layer['path']=path
    return config
if __name__=='__main__':
    source,generation,dest=sys.argv[1:];source=Path(source);dest=Path(dest)
    assert not dest.exists() and not dest.is_symlink()
    result=externalize(json.loads(source.read_text()),generation)
    with dest.open('x') as out:json.dump(result,out)
