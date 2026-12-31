import json
import psycopg
from psycopg import sql
c=psycopg.connect(autocommit=True)
cur=c.cursor()
def fetch(query,args=()):
 cur.execute(query,args);return cur.fetchall()
out={}
for g in ['point','line','polygon']:
 t='planet_osm_'+g
 a=sql.Identifier('map_region',t);b=sql.Identifier('alltags',t)
 columns=sql.SQL("id,name,kind,category,label_priority,overview,ST_AsEWKB(way) AS wkb")
 def rows(table):return fetch(sql.SQL("SELECT {},tags FROM {} ORDER BY id,wkb").format(columns,table))
 old=rows(a);new=rows(b);assert len(old)==len(new); extras={}
 for x,y in zip(old,new):
  assert x[:-1]==y[:-1]
  assert all(y[-1].get(k)==v for k,v in x[-1].items())
  for k in (y[-1].keys()-x[-1].keys()):extras[k]=extras.get(k,0)+1
 top=sorted(extras.items(),key=lambda x:-x[1])[:12]
 # Cross-check an actual new tag dynamic SQL predicate, parameterized key/value.
 key=top[0][0];q=sql.SQL("SELECT count(*) FROM {} WHERE tags ? %s")
 count=fetch(q.format(b),(key,))[0][0]
 assert count>0
 out[g]={'rows':len(old),'old_tags_subset':True,'additional_distinct_keys':len(extras),'new_tag_query':{key:count},'top_added':top}
out['sizes']=dict(fetch("SELECT n.nspname, sum(pg_total_relation_size(c.oid))::bigint FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname IN ('map_region','alltags') AND c.relkind='r' GROUP BY n.nspname"))
print(json.dumps(out,ensure_ascii=False,indent=2))
