//go:build linux

package main

import (
    "context"
    "io"
    "errors"

    "github.com/jackc/pgx/v4"
    "github.com/jackc/pgx/v4/pgxpool"
)

// The caller passes only the generation-authenticated compiler SQL and the
// same configured Tegola provider URI. XYZ are positional query parameters,
// never interpolated into SQL. One bounded read-only source query yields
// ordinary ST_AsMVT page rows; no HTTP service or second vector store.
func queryCompletePageBundle(ctx context.Context,uri,compiledSQL,group string,z,x,y uint,w io.WriteSeeker)([]completePageDescriptor,error){
    if uri==""||compiledSQL==""||len(compiledSQL)>256*1024||!groupName(group)||z>22||x>=1<<z||y>=1<<z{return nil,errors.New("invalid complete page query contract")}
    poolCfg,err:=pgxpool.ParseConfig(uri);if err!=nil{return nil,errors.New("page source configuration invalid")};cfg:=poolCfg.ConnConfig
    if cfg.RuntimeParams==nil{cfg.RuntimeParams=map[string]string{}}
    cfg.RuntimeParams["default_transaction_read_only"]="on"
    cfg.RuntimeParams["search_path"]="pg_catalog,public"
    cfg.RuntimeParams["statement_timeout"]="10s"
    cfg.RuntimeParams["lock_timeout"]="2s"
    conn,err:=pgx.ConnectConfig(ctx,cfg);if err!=nil{return nil,errors.New("page source connection unavailable")}
    defer conn.Close(context.Background())
    tx,err:=conn.BeginTx(ctx,pgx.TxOptions{AccessMode:pgx.ReadOnly,IsoLevel:pgx.RepeatableRead});if err!=nil{return nil,errors.New("page source transaction unavailable")}
    defer tx.Rollback(context.Background())
    rows,err:=tx.Query(ctx,compiledSQL,int32(z),int32(x),int32(y),group);if err!=nil{return nil,errors.New("page source query failed")}
    defer rows.Close()
    next:=func()(completePageRow,bool,error){
        var r completePageRow
        if !rows.Next(){if rows.Err()!=nil{return r,false,errors.New("page source query failed")};return r,false,nil}
        if err:=rows.Scan(&r.ID,&r.Features,&r.WKBBytes,&r.Bounds[0],&r.Bounds[1],&r.Bounds[2],&r.Bounds[3],&r.Raw);err!=nil{return r,false,errors.New("page source row schema mismatch")}
        if ctx.Err()!=nil{return r,false,errors.New("page source deadline")}
        return r,true,nil
    }
    result,err:=writeCompletePageBundle(w,group,next);if err!=nil{return nil,err}
    rows.Close()
    if err=tx.Commit(ctx);err!=nil{return nil,errors.New("page source transaction failed")}
    return result,nil
}
