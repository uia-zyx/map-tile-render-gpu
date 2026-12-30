//go:build linux

package main

import (
 "context"
 "errors"
 "encoding/json"
 "strings"
 "os"
 "testing"
 "time"
)

// Disposable hosted PostGIS only. One read-only bound query emits two
// complete source pages through the real pinned pgx connection.
func TestActualPageQueryReadOnlyBoundXYZ(t *testing.T){
 uri:=os.Getenv("RUSTMAP_PAGE_QUERY_DSN");if uri==""{t.Skip("disposable PostGIS fixture not configured")}
 const sqlText=`WITH source AS (
 SELECT i::bigint page_id,ST_MakeLine(ST_SetSRID(ST_Point(37+i*.001,54),4326),ST_SetSRID(ST_Point(37+i*.001,54.001),4326)) geom
 FROM generate_series(0,1) i WHERE $1::integer=14 AND $2::integer=5000 AND $3::integer=5000 AND current_setting('transaction_read_only')='on'
 ), prepared AS(SELECT page_id,geom,ST_AsBinary(geom,'NDR') wkb FROM source),
 packets AS(SELECT page_id,ST_AsMVTGeom(ST_Centroid(ST_TileEnvelope($1,$2,$3)),ST_TileEnvelope($1,$2,$3),4096,1024,false) geom,
 'rmsw1:'||replace(encode(decode(md5(page_id::text),'hex')||int4send(0)||int4send(1)||int4send(octet_length(wkb))||sha256(wkb)||wkb,'base64'),chr(10),'') "__rms_full_geometry" FROM prepared)
 SELECT p.page_id,1::bigint,octet_length(p.wkb)::bigint,ST_XMin(Box3D(p.geom)),ST_YMin(Box3D(p.geom)),ST_XMax(Box3D(p.geom)),ST_YMax(Box3D(p.geom)),
 (SELECT ST_AsMVT(q,$4::text,4096,'geom') FROM (SELECT x.geom,x."__rms_full_geometry" FROM packets x WHERE x.page_id=p.page_id) q) FROM prepared p ORDER BY p.page_id`
 f,err:=os.CreateTemp(t.TempDir(),"pg-pages");if err!=nil{t.Fatal(err)};defer f.Close()
 ctx,cancel:=context.WithTimeout(context.Background(),12*time.Second);defer cancel()
 d,err:=queryCompletePageBundle(ctx,uri,sqlText,"l_aa",14,5000,5000,f)
 if err!=nil||len(d)!=2||d[0].ID!=0||d[1].ID!=1||d[0].WKBBytes!=41||d[1].WKBBytes!=41{t.Fatal(d,err)}
 if _,err=f.Seek(0,0);err!=nil{t.Fatal(err)}
 if _,err=readCompletePageBundle(f,"l_aa",nil);err!=nil{t.Fatal(err)}
 // New compiler row shape appends three numeric witnesses; the exact
 // old query above still exercises compatibility with eight columns.
 newSQL:=strings.Replace(sqlText," FROM prepared p ORDER BY p.page_id",",octet_length(p.wkb)::bigint,0::bigint,0::bigint FROM prepared p ORDER BY p.page_id",1)
 if newSQL==sqlText{t.Fatal("new page projection fixture absent")}
 if _,err=f.Seek(0,0);err!=nil{t.Fatal(err)};if err=f.Truncate(0);err!=nil{t.Fatal(err)}
 next,err:=queryCompletePageBundle(ctx,uri,newSQL,"l_aa",14,5000,5000,f)
 if err!=nil||len(next)!=2||next[0]!=d[0]||next[1]!=d[1]{t.Fatal(next,err)}
 // The hybrid SQL fallback has the same eight legacy page columns (after
 // the mode/feature projection) or the new eleven-column numeric witness.
 // Exercise both with actual PostGIS MVT, not a mocked row scanner.
 for _,metrics:=range []bool{false,true}{
  hybrid:="/*rms_go_spatial_xyz_hybrid_v1*/WITH p(page,features,wkb_bytes,minx,miny,maxx,maxy,pbf) AS ("+sqlText+") SELECT 1::int AS __rms_mode,NULL::text"+strings.Repeat(",NULL::float8",8)+",NULL::bigint,NULL::bytea,NULL::text,NULL::bigint,2147483648::bigint+p.page AS __rms_page_id,p.features,p.wkb_bytes,p.minx,p.miny,p.maxx,p.maxy,p.pbf"
  if metrics{hybrid+=",p.wkb_bytes::bigint AS __rms_largest_feature_wkb,0::bigint AS __rms_oversize_features,0::bigint AS __rms_missing_features"}
  hybrid+=" FROM p ORDER BY p.page"
  if _,err=f.Seek(0,0);err!=nil{t.Fatal(err)};if err=f.Truncate(0);err!=nil{t.Fatal(err)}
  actual,err:=queryCompletePageBundle(ctx,uri,hybrid,"l_aa",14,5000,5000,f)
  if err!=nil||len(actual)!=2{t.Fatal(actual,err)}
  for i,want:=range d{want.ID+=0x80000000;if actual[i]!=want{t.Fatalf("hybrid fallback changed complete page %#v != %#v",actual[i],want)}}
 }
 // Real PostgreSQL error: classify SQLSTATE only, never raw detail.
 _,err=queryCompletePageBundle(ctx,uri,"SELECT 1/($1::int-$1::int),$2::int,$3::int,$4::text","l_aa",14,5000,5000,f)
 if err==nil{t.Fatal("expected actual SQL error")}
 failure:=pageQueryError(err);if failure.SQLState!="22012"||failure.Error!="page_query_failed"||(failure.PagePhase!="query"&&failure.PagePhase!="rows"){t.Fatalf("actual SQLSTATE receipt mismatch %#v",failure)}
 t.Logf("ACTUAL_READ_ONLY_BOUND_POSTGIS_PAGE_QUERY_PASS sanitized_phase=%s sqlstate=%s",failure.PagePhase,failure.SQLState)
}

type syntheticPageSQLError struct{state string}
func(e syntheticPageSQLError)Error()string{return "sensitive SQL and credentials MUST NOT appear"}
func(e syntheticPageSQLError)SQLState()string{return e.state}
func TestPageQueryErrorReceiptIsSanitized(t *testing.T){
 f:=pageQueryError(pageSourceFailure(context.Background(),"rows",syntheticPageSQLError{"57014"},7));if f.Error!="deadline"||f.PagePhase!="rows"||f.SQLState!="57014"||f.PageRows!=7{t.Fatal(f)}
 raw,err:=json.Marshal(f);if err!=nil||strings.Contains(string(raw),"sensitive"){t.Fatal("raw source error leaked")}
 f=pageQueryError(pageSourceFailure(context.Background(),"untrusted phase",syntheticPageSQLError{"a!bad"},1));if f.PagePhase!="stage"||f.SQLState!=""{t.Fatal("untrusted phase/state leaked",f)}
 f=pageQueryError(pageSourceFailure(context.Background(),"scan",errors.New("sensitive source column"),0));if f.PagePhase!="scan"||f.Error!="page_query_failed"{t.Fatal(f)}
}
