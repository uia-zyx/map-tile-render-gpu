"""Validate semantic parity before summarizing physical cache benchmarks."""
import collections,json,pathlib,statistics,sys
root=pathlib.Path(sys.argv[1]);modes=['aggregate','group','layer'];rounds=['1','2'];initials={};restarts={};mutations={}
def semantic(v):return v['logical'] if 'logical'in v else v['rgba']
for r in rounds:
 for m in modes:
  d=root/f'{r}-{m}'
  initials[r,m]=json.loads((d/'initial.json').read_text());restarts[r,m]=json.loads((d/'restart.json').read_text());mutations[r,m]=json.loads((d/'mutation.json').read_text())
ref=initials['1','group'];ref_sig={k:semantic(v) for k,v in ref['signatures'].items()}
for (r,m),v in initials.items():
 assert v['selectors']==ref['selectors'],(r,m,'logical selection mismatch')
 sig={k:semantic(x) for k,x in v['signatures'].items()};assert sig.keys()==ref_sig.keys(),(r,m,'test key mismatch')
 mismatches=[k for k in sig if sig[k]!=ref_sig[k]]
 assert not mismatches,(r,m,'logical PBF/PNG RGBA mismatch',mismatches[:20])
 assert v['disk']['source_contracts'],(r,m)
 if m in ('aggregate','group'):assert v['disk']['source_contracts']==ref['disk']['source_contracts'],(r,m,'A/C physical query contracts differ; storage comparison unfair')
print('CACHE_LAYOUT_EXACT_ALL_MODES_PASS',len(ref_sig),'request semantics, both rounds, logical feature multiset and native RGBA',flush=True)
rows=collections.defaultdict(list)
for dataset in (initials,restarts,mutations):
 for (r,m),doc in dataset.items():
  for row in doc['records']:rows[m,row['phase'],row['label']].append(row)
def med(seq):return round(statistics.median(seq),3)
def optional_median(values):
 v=[x for x in values if x is not None];return med(v) if v else None
summary=[]
for (m,phase,label),r in sorted(rows.items()):
 summary.append({'mode':m,'phase':phase,'label':label,'runs':len(r),'clients':r[0]['clients'],'kind':r[0]['kind'],'selection':r[0]['selection'],'p50_ms_median':med([x['p50_ms'] for x in r]),'p95_ms_median':med([x['p95_ms'] for x in r]),'p95_ms_worst':max(x['p95_ms'] for x in r),'wall_ms_median':med([x['wall_ms'] for x in r]),'throughput_tiles_sec_median':med([x['tiles_per_second'] for x in r]),'runtime_mvt_per_run':[x['sql_mvt'] for x in r],'direct_sql_per_run':[x['sql_direct'] for x in r],'renderer_cpu_us_median':optional_median([x['resources']['renderer']['cpu_delta_us'] for x in r]),'postgres_cpu_us_median':optional_median([x['resources']['postgres']['cpu_delta_us'] for x in r]),'renderer_rss_peak_sample_bytes':max((x['resources']['renderer']['rss_after_bytes'] or 0 for x in r),default=0) or None,'renderer_cgroup_peak_bytes':max((x['resources']['renderer']['cgroup_peak_after'] or 0 for x in r),default=0) or None})
disks=[{'round':r,'mode':m,'physical_query_groups':v['disk']['source_groups'],'before':v['disk']['before'],'after':v['disk']['after']} for (r,m),v in sorted(initials.items())]
payload=[]
for (r,m),v in sorted(initials.items()):
 seen=[]
 for k,s in sorted(v['signatures'].items()):
  if k.startswith('pbf:'):seen.append({'key':k,'physical_rows':s['physical_rows'],'logical_rows':s['logical_rows'],'expanded_bytes':s['expanded_bytes'],'compressed_bytes':s['compressed_bytes']})
 payload.append({'round':r,'mode':m,'pbf':seen})
out={'source_sha256':'88e6a4be6c4545b357bb5be662a4ecf6df9c886c52ae39bc6aa2938c5c85b9b0','scope':'actual CPU server HTTP; final PNG cache disabled; two balanced orders; warm DB not reset; no physical GPU or MapLibre FPS claim','exact_semantics':len(ref_sig),'disks':disks,'payloads':payload,'cohort_summary':summary,'mutations':[{ 'round':r,'mode':m,**v['mutation']} for (r,m),v in sorted(mutations.items())]}
(root/'cache-layout-summary.json').write_text(json.dumps(out,indent=2))
for d in disks:print('CACHE_LAYOUT_DISK',json.dumps(d,separators=(',',':')),flush=True)
for r in summary:print('CACHE_LAYOUT_SUMMARY',json.dumps(r,separators=(',',':')),flush=True)
