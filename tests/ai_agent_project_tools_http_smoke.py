#!/usr/bin/env python3
"""Real selected PostGIS query/tool execution and review-only draft; loopback mock only."""
import json,os,pathlib,socket,subprocess,sys,tempfile,threading,time
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from urllib.request import Request,urlopen
from urllib.error import HTTPError
binary=pathlib.Path(sys.argv[1]).resolve();outdir=pathlib.Path(sys.argv[2]).resolve()
repo=pathlib.Path(__file__).resolve().parents[1]
seen=[];proposal={"style":{"fill":[0,0,0,0],"stroke":[0,0,0,1],"point":[1,0,0,1],"width":1,"radius":6,"generalize":False},"visible":True,"opacity":None}
def decision(action,layer=None,columns=None,filter=None,proposal_json=None,reply=""):
 return {"action":action,"layer":layer,"columns":columns or [],"filter_json":json.dumps(filter) if filter is not None else None,"limit":10,"reply":reply,"proposal_json":json.dumps(proposal_json) if proposal_json is not None else None}
class Provider(BaseHTTPRequestHandler):
 def do_POST(self):
  raw=json.loads(self.rfile.read(int(self.headers["content-length"])))
  data=json.loads(raw["messages"][1]["content"]);seen.append(data)
  text=json.dumps(data);assert "fixture-only-tool-key" not in text and "MAP_TILE_TEST_POSTGIS_DSN" not in text
  assert "password=" not in text and "/tmp/" not in text and "UNSELECTED-LAYER-SECRET" not in text
  assert "INTERNAL-QUERY-GROUP-ID" not in text and "WHERE id <> 'd'" not in text
  msg=data["message"];obs=data["observations"];n=len(obs)
  if msg=="Inspect project and check query":
   if n==0:d=decision("project_info")
   elif n==1:
    assert obs[0]["result"]["selected_count"]==1 and obs[0]["result"]["ordered_layers"][0]["alias"]=="L1"
    tree=obs[0]["result"]["saved_tree"]
    assert tree["title"]=="tool-project" and tree["selected_source_count"]==1 and len(tree["nodes"])==1
    group=tree["nodes"][0];assert group["kind"]=="group" and group["alias"]=="G1" and group["filter"]["value"]=="d" and group["query_source"]=="S1" and group["min_zoom"]==1 and group["max_zoom"]==18
    child=group["children"][0];assert len(group["children"])==1 and child["alias"]=="L1" and child["source"]=="S1"
    assert "source_id" not in json.dumps(tree) and "places"!=child["alias"]
    d=decision("inspect_style","L1")
   elif n==2:
    result=obs[1]["result"];assert result["effective_style"]["label"]["field"]=="id"
    assert result["effective_style"]["point_outline"]["width"]==1
    assert result["inherited_filter"]=={"op":"ne","column":"id","value":"d"} and result["proposal_scope"]["review_only"] is True
    assert result["proposal_scope"]["advanced_style_changes"] is True
    assert result["min_zoom"]==1 and result["max_zoom"]==18
    assert result["query_group"] is True and result["raster_display"] is None
    assert result["effective_style"]["expressions"]["radius"]["op"]=="rules"
    d=decision("query_check","L1",["id"],{"op":"eq","column":"id","value":"d"})
   elif n==3:
    result=obs[2]["result"];assert result["valid"] and result["preview"]["executed"] is False
    assert result["execution"]["executed"] is True and result["execution"]["observed_rows"]==0 and not result["execution"]["rows_returned"],result
    d=decision("query_check","L1",["id"],{"op":"eq","column":"id","value":"a"})
   elif n==4:
    result=obs[3]["result"];assert result["execution"]["observed_rows"]==1 and result["execution"]["sample_only"]
    d=decision("propose_style","L1",proposal_json=proposal)
   else:
    assert obs[4]["result"]["valid"] and obs[4]["result"]["review_only"]
    assert "layer_id" not in obs[4]["result"]["proposal"]
    d=decision("finish",reply="Verified inherited filter, one bounded sample row, and draft proposal.")
  elif msg in ("Explain typed query","Explain without consent","Explain unapproved predicate"):
   if not n:d=decision("query_explain","L1",["id"],{"op":"eq","column":"score" if msg=="Explain unapproved predicate" else "id","value":"20" if msg=="Explain unapproved predicate" else "a"})
   else:
    result=obs[0]["result"]
    if msg=="Explain typed query":
     assert result["planned"] is True and result["analyzed"] is False and result["query_executed"] is False and result["rows_returned"] is False and result["restricted_role"] is True,result
     assert result["estimates_only"] and result["nodes"] and result["nodes"][0]["node"]=="Limit",result
     assert all(set(node)=={"node","startup_cost","total_cost","estimated_rows","estimated_width"} for node in result["nodes"])
    else:assert result["planned"] is False and result["query_executed"] is False,result
    d=decision("finish",reply="Reviewed plan estimates, not query execution.")
  elif msg in ("Propose SVG symbol","Browser symbol proposal","Reject unsafe SVG"):
   if not n:
    shape={"kind":"circle","cx":32,"cy":32,"r":22,"paint":{"fill":"#127ea1","stroke":"#001122","stroke_width":3}}
    if msg=="Reject unsafe SVG":shape["paint"]["fill"]="url(https://evil.invalid)"
    d=decision("propose_svg","L1",proposal_json={"title":"Fixture symbol","shapes":[shape]})
   else:
    result=obs[0]["result"]
    assert "preview_png" not in result and "svg" not in result and "proposal" not in result,result
    assert result["valid"]==(msg!="Reject unsafe SVG"),result
    if result["valid"]:assert result["preview_ready"] and result["review_only"]
    d=decision("finish",reply="Review the symbol draft; project unchanged.")
  elif msg=="Inspect raster style":
   if not n:d=decision("inspect_style","L1")
   else:
    result=obs[0]["result"]
    assert result["kind"]=="raster" and result["raster_display"]=={"black":12.0,"white":220.0,"gamma":1.5,"transparent_rgb":[0,0,0]}
    assert result["query_group"] is False and result["inherited_filter"] is None
    assert result["proposal_scope"]["basic_style"] is False and result["proposal_scope"]["advanced_style_changes"] is False
    d=decision("finish",reply="Reviewed raster display settings only.")
  elif msg=="Validate without sample consent":
   if not n:d=decision("query_check","L1",["id"],{"op":"eq","column":"id","value":"a"})
   else:
    assert obs[0]["result"]["valid"] and not obs[0]["result"]["execution"]["executed"]
    assert "observed_rows" not in obs[0]["result"]["execution"]
    d=decision("finish",reply="Validated only; no row execution.")
  elif msg=="Unapproved predicate":
   if not n:d=decision("query_check","L1",["id"],{"op":"eq","column":"score","value":"20"})
   else:
    assert obs[0]["result"]["valid"] and not obs[0]["result"]["execution"]["executed"]
    assert "approved" in obs[0]["result"]["execution"]["reason"]
    d=decision("finish",reply="No execution on unapproved field.")
  elif msg=="Invalid query":
   if not n:d=decision("query_check","L1",["not_a_column"],{"op":"eq","column":"id","value":"a"})
   else:
    assert not obs[0]["result"]["valid"] and not obs[0]["result"]["execution"]["executed"]
    d=decision("finish",reply="Invalid projection.")
  elif msg=="Invalid proposal":
   if not n:d=decision("propose_style","L1",proposal_json={"style":{"point":[1,0,0,1]},"visible":True,"opacity":2})
   else:
    assert not obs[0]["result"]["valid"]
    d=decision("finish",reply="Rejected.")
  elif msg in ("Advanced style proposal","Browser style proposal"):
   if not n:d=decision("inspect_style","L1")
   elif n==1:
    assert obs[0]["result"]["effective_style"]["label"]["field"]=="id"
    d=decision("propose_style_patch","L1",proposal_json={"changes":{"point":[1,0,0,1],"radius":6,"label":{"size":20,"extra_lines":[{"field":"id","suffix":"!"}],"background":{"color":[1,1,1,0.5],"padding":2},"offset_px":[0,-24]},"point_outline":{"width":2}},"visible":None,"opacity":None})
   else:
    result=obs[1]["result"];assert result["valid"] and result["unspecified_fields_preserved"]
    patch=result["proposal"]["style_patch"]
    assert patch["label"]["field"]=="id" and patch["label"]["size"]==20
    assert patch["label"]["extra_lines"]==[{"field":"id","suffix":"!"}] and patch["label"]["background"]=={"color":[1,1,1,0.5],"padding":2} and patch["label"]["offset_px"]==[0,-24]
    assert patch["point_outline"]["color"]==[1,1,1,1] and patch["point_outline"]["width"]==2
    assert "base_style_fields" not in result["proposal"],"base snapshot must remain browser-only"
    d=decision("finish",reply="Review the advanced red marker draft.")
  elif msg in ("Invalid advanced property","Unknown style property","Guessed asset","Guessed mask"):
   if not n:
    changes={"label":{"size":100}} if msg=="Invalid advanced property" else {"label":{"background":{"color":[1,1,1,0.5],"padding":2,"unknown_widget":True}}} if msg=="Unknown style property" else {"point_asset":{"asset_id":"f"*64}} if msg=="Guessed asset" else {"spatial_mask":{"sources":[{"layer_id":"other","operation":"include"}]}}
    d=decision("propose_style_patch","L1",proposal_json={"changes":changes,"visible":None,"opacity":None})
   else:
    assert not obs[0]["result"]["valid"]
    d=decision("finish",reply="Rejected unsafe or invalid advanced style.")
  else:raise AssertionError(msg)
  body=json.dumps({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":json.dumps(d)}}]}).encode()
  self.send_response(200);self.send_header("Content-type","application/json");self.send_header("Content-Length",str(len(body)));self.end_headers();self.wfile.write(body)
 def log_message(self,*a):pass

def main(root):
 provider=ThreadingHTTPServer(("127.0.0.1",0),Provider);threading.Thread(target=provider.serve_forever,daemon=True).start()
 with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
 base=f"http://127.0.0.1:{port}";env={k:v for k,v in os.environ.items() if not k.startswith("MAP_")}
 env.update(MAP_TILE_TEST_POSTGIS_DSN=os.environ["MAP_TILE_TEST_POSTGIS_DSN"],MAP_CONFIG=str(root/"config.json"),MAP_RENDERER="cpu",MAP_BIND=f"127.0.0.1:{port}",MAP_PROJECTS_DIR=str(root/"projects"),MAP_WEB_DIST=str(repo/"web/dist"),MAP_AI_ENABLE="1",MAP_AI_AGENT="1",MAP_AI_ALLOW_HTTP="1",MAP_AI_BASE_URL=f"http://127.0.0.1:{provider.server_port}/v1",MAP_AI_API_KEY="fixture-only-tool-key",MAP_AI_MODEL="fixture",MAP_AI_AGENT_MODELS="fixture=131072",MAP_AI_REQUESTS_PER_MINUTE="30",MAP_AI_AGENT_COLUMNS="id",MAP_AI_AGENT_MAX_STEPS="10",MAP_MANUAL_SQL="1")
 style={"point":[0,0,1,1],"radius":4,"generalize":False,"label":{"field":"id","size":12,"placement":"point"},"point_outline":{"color":[1,1,1,1],"width":1},
        "expressions":{"radius":{"op":"rules","rules":[{"min_zoom":0,"max_zoom":22,"predicate":{"kind":"condition","condition":{"input":{"kind":"zoom"},"op":"gte","value":0}},"stop":True,"value":4}],"fallback":4}}}
 ppm=root/"input.ppm";ppm.write_bytes(b"P6\n2 2\n255\n"+bytes([0,20,40,60,80,100,120,140,160,180,200,220]))
 raster=root/"raster-fixture.tif"
 subprocess.run(["gdal_translate","-q","-of","GTiff","-a_srs","EPSG:3857","-a_ullr","0","0","256","-256",str(ppm),str(raster)],check=True,timeout=30)
 display={"black":12,"white":220,"gamma":1.5,"transparent_rgb":[0,0,0]}
 cfg={"renderer":"cpu","view":{"lon":45,"lat":-33,"zoom":2},"layers":[{"id":"places","title":"Places fixture","kind":"postgis","style":style},
     {"id":"raster-source","title":"Raster fixture","kind":"raster","path":str(raster),"style":{"generalize":False},"raster_display":display}],
 "catalog":{"sources":[{"id":"fixture","title":"Fixture PostGIS","dsn_env":"MAP_TILE_TEST_POSTGIS_DSN","tables":[{"id":"features","schema":"map_tile_test","table":"parsed_features","geometry_column":"geom"}]}],
 "trees":[{"source_id":"fixture","table_id":"features","nodes":[{"kind":"layer","layer_id":"places"}]}]}}
 (root/"config.json").write_text(json.dumps(cfg));log=root/"server.log"
 with log.open("wb") as stream:
  proc=subprocess.Popen([str(binary)],env=env,cwd=root,stdout=stream,stderr=subprocess.STDOUT)
  try:
   def call(path,payload=None,method=None,headers=None):
    req=Request(base+path,data=None if payload is None else json.dumps(payload).encode(),method=method,headers={"Content-Type":"application/json",**(headers or {})})
    try:
     with urlopen(req,timeout=90) as r:return r.status,json.load(r)
    except HTTPError as e:return e.code,e.read().decode(errors="replace")
   def ok(path,payload=None,method=None):
    rc,v=call(path,payload,method);assert rc==200,(path,rc,v);return v
   for _ in range(150):
    try:rc,st=call("/ai/agent/status");break
    except OSError:time.sleep(.15)
   else:raise RuntimeError("server not ready")
   assert st["enabled"] and st["draft_proposals"] and "query_check" in st["tools"] and "query_explain" in st["tools"] and "propose_svg" in st["tools"] and not st["python_execution"]
   src=[{"kind":"catalog","id":"source","source_id":"fixture","table_id":"features"}]
   leaf={"kind":"layer","id":"places","title":"Places fixture","source_id":"source","style":style}
   group={"kind":"group","id":"INTERNAL-QUERY-GROUP-ID","title":"Group","query_source_id":"source","min_zoom":1,"max_zoom":18,"children":[leaf]}
   other={**leaf,"id":"other","title":"UNSELECTED-LAYER-SECRET"}
   image={"kind":"layer","id":"image","title":"Raster fixture","source_id":"raster-alias","style":{"generalize":False},"raster_display":display}
   for project in ("tool-project","tool-browser","other-project"):
    path="/api/projects/"+project
    ok(path,{"title":project,"clone_configured":False})
    if project!="other-project":
     sources=src+([{"kind":"configured","id":"raster-alias","layer_id":"raster-source"}] if project=="tool-project" else [])
     extra=[other,image] if project=="tool-project" else []
     ok(path,{"title":project,"sources":sources,"nodes":[group]+extra},method="PUT")
     normalized=ok(path+"/manual-query/validate",{"source_alias":"source","sql":"SELECT * FROM map_tile_test.parsed_features WHERE id <> 'd'"})
     assert normalized["executed"] is False and normalized["filter"]=={"op":"ne","column":"id","value":"d"}
     ok(path,{"title":project,"sources":sources,"nodes":[{**group,"filter":normalized["filter"]}]+extra},method="PUT")
   path="/api/projects/tool-project/ai/agent";before=ok("/api/projects/tool-project")
   common={"model":"fixture","expected_router":st["router"],"layers":["places"],"consent":True}
   if os.environ.get("MAP_AI_TEST_SECURE_ONLY")=="1":
    import base64
    for msg,extra in [("Explain typed query",{"sample_consent":True,"sample_columns":["id"]}),("Explain without consent",{}),("Explain unapproved predicate",{"sample_consent":True,"sample_columns":["id"]})]:
     value=ok(path,{**common,"message":msg,**extra});assert value["complete"] and value["read_only"] and not value["proposals"]
     plan=value["trace"][0]["result"];assert plan["planned"]==(msg=="Explain typed query") and not plan["query_executed"],plan
    value=ok(path,{**common,"message":"Propose SVG symbol"});assert value["complete"] and value["preview_only"] and len(value["symbol_proposals"])==1
    p=value["symbol_proposals"][0];assert p["layer_id"]=="places" and p["width"]==256 and p["height"]==256 and p["review_only"]
    png=base64.b64decode(p["preview_png"].split(",",1)[1]);assert png.startswith(b"\x89PNG\r\n\x1a\n") and len(png)>100
    assert '<circle' in p["svg"] and "href" not in p["svg"] and "preview_png" not in json.dumps(value["trace"])
    rejected=ok(path,{**common,"message":"Reject unsafe SVG"});assert rejected["complete"] and not rejected["symbol_proposals"]
    assert ok("/api/projects/tool-project")==before,"EXPLAIN and SVG proposals must not modify project"
    outdir.mkdir(parents=True,exist_ok=True)
    subprocess.run(["node",str(pathlib.Path(__file__).with_name("ai_agent_project_tools_browser_smoke.mjs")),base,str(outdir)],timeout=180,check=True)
    print("GIS AGENT SECURE TOOLS PASS: actual restricted PostGIS EXPLAIN without ANALYZE, separate consent, native SVG PNG, no project mutations, actual browser review")
    return
   req={**common,"message":"Inspect project and check query","sample_consent":True,"sample_columns":["id"]}
   assert call(path,{**req,"consent":False})[0]==403
   assert call("/api/projects/other-project/ai/agent",req)[0]==400
   assert not seen
   result=ok(path,req);assert result["complete"] and result["read_only"] and result["preview_only"]
   assert result["proposals"][0]["layer_id"]=="places" and result["proposals"][0]["style"]["point"]==[1,0,0,1]
   assert len(result["trace"])==5 and "UNSELECTED-LAYER-SECRET" not in json.dumps(result)
   assert ok("/api/projects/tool-project")==before,"agent must not write"
   raster_result=ok(path,{**common,"layers":["image"],"message":"Inspect raster style"})
   assert raster_result["complete"] and not raster_result["proposals"]
   assert ok("/api/projects/tool-project")==before,"raster inspection must not write"
   for msg,extra in [("Validate without sample consent",{}),("Unapproved predicate",{"sample_consent":True,"sample_columns":["id"]}),("Invalid query",{}),("Invalid proposal",{})]:
    value=ok(path,{**common,"message":msg,**extra});assert value["complete"] and not value["proposals"]
   assert ok("/api/projects/tool-project")==before
   advanced=ok(path,{**common,"message":"Advanced style proposal"})
   p=advanced["proposals"][0]
   assert advanced["complete"] and p["mode"]=="style_patch" and p["style"] is None
   assert p["style_patch"]["label"]["size"]==20 and p["base_style_fields"]["label"]["size"]==12
   assert p["base_style_fields"]["point_outline"]["width"]==1
   assert p["style_patch"]["label"]["offset_px"]==[0,-24] and p["style_patch"]["label"]["extra_lines"]==[{"field":"id","suffix":"!"}]
   assert ok("/api/projects/tool-project")==before
   for msg in ("Invalid advanced property","Unknown style property","Guessed asset","Guessed mask"):
    result=ok(path,{**common,"message":msg});assert result["complete"] and not result["proposals"]
   assert ok("/api/projects/tool-project")==before
   outdir.mkdir(parents=True,exist_ok=True)
   subprocess.run(["node",str(pathlib.Path(__file__).with_name("ai_agent_project_tools_browser_smoke.mjs")),base,str(outdir)],timeout=180,check=True)
   print("GIS AGENT PROJECT TOOLS PASS: selected saved tree and source aliases, real inherited PostGIS filter, bounded typed query, no unapproved execution, native recursive rich label patch, raster display, normalized manual SQL-WHERE, no resource guesses, explicit browser draft")
  except Exception:
   print(log.read_text(errors="replace")[-6000:],file=sys.stderr);raise
  finally:proc.terminate();proc.wait(timeout=10);provider.shutdown();provider.server_close()
if __name__=="__main__":
 with tempfile.TemporaryDirectory(prefix="agent-project-tools-") as work:main(pathlib.Path(work))
