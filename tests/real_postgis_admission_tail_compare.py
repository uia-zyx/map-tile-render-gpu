"""Same hosted Tula CPU A/B/A for redundant synchronous pre-admission revalidation. Oracle is fresh SQL."""
import json,sys,math,statistics
from pathlib import Path
root=Path(sys.argv[1])
files=lambda variant,phase:json.loads((root/variant/f'phase-z12-{phase}.json').read_text())
direct=json.loads((root/'oracle'/'phase-direct-direct.json').read_text())
oracle={tuple(r['xyz']):r for r in direct['rows']}
out={'variants':{},'mismatches':[],'incomplete':[]}
for variant in ('base-a','candidate','base-b'):
    out['variants'][variant]={}
    for phase in ('first','repeat','load'):
        q=files(variant,phase)
        assert q['attribute_witness']==direct['attribute_witness']
        for r in q['rows']:
            assert r.get('cache')!='HIT'
            d=oracle[tuple(r['xyz'])]
            if r['status']==d['status']==200 and not r['partial'] and not d['partial']:
                if r['sha256']!=d['sha256']:out['mismatches'].append((variant,phase,r['name'],r['xyz']))
            else:out['incomplete'].append((variant,phase,r['name'],r['xyz'],r['status'],d['status'],r['partial'],d['partial']))
        if phase=='load':
            groups={k:{m:v[m] for m in ('n','full_200','partial_200','latency_complete','complete_throughput_per_s','resource','source_cache_delta','database_delta')} for k,v in q['summary'].items() if k.startswith('load-')}
            def stats(vals):
                vals=sorted(vals);assert vals
                return {'p50_ms':statistics.median(vals),'p95_ms':vals[math.ceil(.95*len(vals))-1],'max_ms':vals[-1]}
            for k,g in groups.items():
                round_id=k.split('-')[1]
                rr=[r for r in q['rows'] if r['name'].endswith('-'+round_id)]
                assert len(rr)==g['n']
                g['actual_stages']={x:stats([r['composite_stages'][x] for r in rr]) for x in ('source_wait_ms','geometry_ms','rasterize_ms','candidate_ms','labels_symbols_ms','duration_ms')}
                g['actual_queue_ms']=stats([r['stage_sum_ms'].get('composite_queue',0) for r in rr])
            out['variants'][variant][phase]=groups
        else:
            row=next(r for r in q['rows'] if r['name']=='vector-z18')
            out['variants'][variant][phase]={
                'z18':{k:row.get(k) for k in ('xyz','ms','server_ms','composite_stages','source_outcomes','stage_sum_ms')},
                'group':q['summary']['vector-z18'],
                'z22':next({k:r.get(k) for k in ('xyz','ms','server_ms','composite_stages','source_outcomes')} for r in q['rows'] if r['name']=='vector-z22')
            }
(root/'admission-tail-paired.json').write_text(json.dumps(out,indent=2))
brief={a:{b:(d if b!='load' else {k:{'p50_p95_max':v['latency_complete'],'throughput':v['complete_throughput_per_s'],'complete':v['full_200'],'sql':v['database_delta'].get('spatial_render',{}).get('calls',0),'resource':v['resource'],'cache':v['source_cache_delta']} for k,v in d.items()}) for b,d in c.items()} for a,c in out['variants'].items()}
print('ADMISSION_TAIL_ABA',json.dumps({'variants':brief,'incomplete':out['incomplete'],'mismatches':out['mismatches']}),flush=True)
assert not out['mismatches'],out['mismatches']

assert not out['incomplete'],out['incomplete']
