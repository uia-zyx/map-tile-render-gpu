//go:build linux

package main

import (
 "context"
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
 t.Log("ACTUAL_READ_ONLY_BOUND_POSTGIS_PAGE_QUERY_PASS")
}
