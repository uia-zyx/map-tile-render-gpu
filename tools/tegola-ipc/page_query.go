//go:build linux

package main

import (
    "context"
    "io"
    "errors"
    "strings"

    "github.com/jackc/pgx/v4"
    "github.com/jackc/pgx/v4/pgxpool"
)

// A deliberately non-wrapping error receipt. Only fixed phases and a
// validated SQLSTATE leave the local producer; SQL, DSN, table/column names
// and arbitrary pgx error messages never enter logs or IPC.
type pageQueryFailure struct{Phase,State string;Deadline bool;Rows uint32}
func(e *pageQueryFailure)Error()string{return "page source "+e.Phase+" failed"}
func pageSourceFailure(ctx context.Context,phase string,err error,rows uint32)error{
    switch phase{case "config","connect","begin","query","rows","scan","commit","stage":default:phase="stage"}
    f:=&pageQueryFailure{Phase:phase,Rows:rows}
    var pg interface{SQLState()string}
    if errors.As(err,&pg){state:=pg.SQLState();if len(state)==5{valid:=true;for _,c:=range []byte(state){if !(c>='0'&&c<='9'||c>='A'&&c<='Z'){valid=false;break}};if valid{f.State=state}}}
    f.Deadline=errors.Is(err,context.DeadlineExceeded)||ctx.Err()==context.DeadlineExceeded||f.State=="57014"
    return f
}

// The caller passes only the generation-authenticated compiler SQL and the
// same configured Tegola provider URI. XYZ are positional query parameters,
// never interpolated into SQL. One bounded read-only source query yields
// ordinary ST_AsMVT page rows; no HTTP service or second vector store.
func queryCompletePageBundle(ctx context.Context,uri,compiledSQL,group string,z,x,y uint,w io.WriteSeeker)([]completePageDescriptor,error){
    if uri==""||compiledSQL==""||len(compiledSQL)>256*1024||!groupName(group)||z>22||x>=1<<z||y>=1<<z{return nil,pageSourceFailure(ctx,"config",errors.New("invalid complete page query contract"),0)}
    poolCfg,err:=pgxpool.ParseConfig(uri);if err!=nil{return nil,pageSourceFailure(ctx,"config",err,0)};cfg:=poolCfg.ConnConfig
    if cfg.RuntimeParams==nil{cfg.RuntimeParams=map[string]string{}}
    cfg.RuntimeParams["default_transaction_read_only"]="on"
    cfg.RuntimeParams["search_path"]="pg_catalog,public"
    cfg.RuntimeParams["statement_timeout"]="10s"
    cfg.RuntimeParams["lock_timeout"]="2s"
    conn,err:=pgx.ConnectConfig(ctx,cfg);if err!=nil{return nil,pageSourceFailure(ctx,"connect",err,0)}
    defer conn.Close(context.Background())
    tx,err:=conn.BeginTx(ctx,pgx.TxOptions{AccessMode:pgx.ReadOnly,IsoLevel:pgx.RepeatableRead});if err!=nil{return nil,pageSourceFailure(ctx,"begin",err,0)}
    defer tx.Rollback(context.Background())
    rows,err:=tx.Query(ctx,compiledSQL,int32(z),int32(x),int32(y),group);if err!=nil{return nil,pageSourceFailure(ctx,"query",err,0)}
    defer rows.Close()
    if strings.HasPrefix(compiledSQL,goSpatialMarker)||goSpatialXYZProfile(compiledSQL){
        features,err:=goSpatialRead(rows,group);if err!=nil{return nil,pageSourceFailure(ctx,"rows",err,0)}
        rows.Close();if err=tx.Commit(ctx);err!=nil{return nil,pageSourceFailure(ctx,"commit",err,uint32(len(features)))}
        result,err:=goSpatialCompletePages(ctx,features,w,group,z,x,y,goSpatialXYZProfile(compiledSQL),strings.HasPrefix(compiledSQL,goSpatialAutoMarker));if err!=nil{return nil,pageSourceFailure(ctx,"stage",err,uint32(len(features)))};return result,nil
    }
    var consumed uint32
    next:=func()(completePageRow,bool,error){
        var r completePageRow
        if !rows.Next(){if err:=rows.Err();err!=nil{return r,false,pageSourceFailure(ctx,"rows",err,consumed)};return r,false,nil}
        if err:=rows.Scan(&r.ID,&r.Features,&r.WKBBytes,&r.Bounds[0],&r.Bounds[1],&r.Bounds[2],&r.Bounds[3],&r.Raw);err!=nil{return r,false,pageSourceFailure(ctx,"scan",err,consumed)}
        if ctx.Err()!=nil{return r,false,pageSourceFailure(ctx,"rows",ctx.Err(),consumed)}
        consumed++;return r,true,nil
    }
    result,err:=writeCompletePageBundle(w,group,next);if err!=nil{return nil,err}
    rows.Close()
    if err=tx.Commit(ctx);err!=nil{return nil,pageSourceFailure(ctx,"commit",err,consumed)}
    return result,nil
}
