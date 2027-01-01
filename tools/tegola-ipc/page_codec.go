//go:build linux

package main

// Bounded complete-feature pages are ordinary MVT bytes in the same Tegola
// namespace. This codec is producer staging only; Rust validates source
// membership, exact WKB, bounds and identities before publication.
import (
    "bytes"
    "crypto/sha256"
    "encoding/binary"
    "encoding/hex"
    "errors"
    "io"
    "math"
)

const pageBundleMagic="RMSP1"
const maxParentPages=128
const maxPageBundleBytes=32<<20
const pageHeaderBytes=4+4+8+32+4+32

type completePageDescriptor struct {
    ID uint32 `json:"id"`
    Features uint32 `json:"features"`
    WKBBytes uint64 `json:"wkb_bytes"`
    Bounds [4]float64 `json:"bbox"`
    Bytes uint32 `json:"bytes"`
    SHA string `json:"sha256"`
}
type completePageRow struct {
    ID int64
    Features int64
    WKBBytes int64
    Bounds [4]float64
    Raw []byte
    // New compiler queries report only numeric source admission witnesses.
    // Legacy frozen eight-column queries remain readable without them.
    MetricsKnown bool
    LargestFeatureWKB int64
    OversizeFeatures int64
    MissingFeatures int64
}
type completePageRecord struct { Descriptor completePageDescriptor; Gzip []byte }

func validPageBounds(b [4]float64)bool{
    for i,v:=range b{if math.IsNaN(v)||math.IsInf(v,0)||math.Abs(v)>[]float64{180,90,180,90}[i]{return false}}
    return b[0]<=b[2]&&b[1]<=b[3]
}
// Numeric-only failure witness from the exact attempted page. This preserves
// the ordinary per-page and aggregate stage limits and contains no payload,
// SQL, source properties or filesystem path.
type pageStageReceipt struct{
 Reason string `json:"reason"`
 PageID int64 `json:"page_id"`
 Features int64 `json:"features"`
 WKBBytes int64 `json:"wkb_bytes"`
 ExpandedBytes int `json:"expanded_bytes"`
 CompressedBytes int `json:"compressed_bytes"`
 CompletedPages int `json:"completed_pages"`
 StagedBytes int `json:"staged_bytes"`
 LargestFeatureWKB int64 `json:"largest_feature_wkb,omitempty"`
 OversizeFeatures int64 `json:"oversize_features,omitempty"`
 MissingFeatures int64 `json:"missing_features,omitempty"`
}
type pageStageFailure struct{receipt pageStageReceipt}
func(e *pageStageFailure)Error()string{return "page stage "+e.receipt.Reason}
func pageStageError(reason string,row completePageRow,compressed,completed,staged int)error{
    return &pageStageFailure{pageStageReceipt{Reason:reason,PageID:row.ID,Features:row.Features,WKBBytes:row.WKBBytes,ExpandedBytes:len(row.Raw),CompressedBytes:compressed,CompletedPages:completed,StagedBytes:staged,LargestFeatureWKB:row.LargestFeatureWKB,OversizeFeatures:row.OversizeFeatures,MissingFeatures:row.MissingFeatures}}
}
func pageRecord(row completePageRow,group string)(completePageRecord,error){
    var p completePageRecord
    if row.ID<0||row.ID>int64(^uint32(0)){return p,pageStageError("invalid_page_id",row,0,0,0)}
    if row.Features<=0||row.Features>20000{return p,pageStageError("page_feature_count",row,0,0,0)}
    if row.MetricsKnown {
        if row.OversizeFeatures<0||row.MissingFeatures<0||row.OversizeFeatures>row.Features||row.MissingFeatures>row.Features-row.OversizeFeatures||row.LargestFeatureWKB<0||row.LargestFeatureWKB>row.WKBBytes{return p,pageStageError("page_frame_invalid",row,0,0,0)}
        if row.MissingFeatures>0{return p,pageStageError("page_missing_geometry",row,0,0,0)}
        if row.OversizeFeatures>0{return p,pageStageError("page_feature_wkb_budget",row,0,0,0)}
        if row.LargestFeatureWKB==0||len(row.Raw)==0{return p,pageStageError("page_mvt_absent",row,0,0,0)}
    }
    if row.WKBBytes<=0||row.WKBBytes>4<<20{return p,pageStageError("page_wkb_bytes",row,0,0,0)}
    if !validPageBounds(row.Bounds){return p,pageStageError("invalid_page_bounds",row,0,0,0)}
    if len(row.Raw)==0{return p,pageStageError("page_missing_payload",row,0,0,0)}
    if len(row.Raw)>maxPageExpanded{return p,pageStageError("page_expanded_bytes",row,0,0,0)}
    order,_,err:=groupFrames(row.Raw,map[string]bool{group:true});if err!=nil||len(order)!=1||order[0]!=group{return p,pageStageError("page_frame_invalid",row,0,0,0)}
    encoded,err:=groupGzip(row.Raw);if err!=nil{return p,pageStageError("page_encode_failed",row,0,0,0)};if len(encoded)>maxPageTile{return p,pageStageError("page_compressed_bytes",row,len(encoded),0,0)}
    sum:=sha256.Sum256(encoded)
    p.Descriptor=completePageDescriptor{uint32(row.ID),uint32(row.Features),uint64(row.WKBBytes),row.Bounds,uint32(len(encoded)),hex.EncodeToString(sum[:])}
    p.Gzip=encoded;return p,nil
}
func writePageRecord(w io.Writer,p completePageRecord)error{
    d:=p.Descriptor
    if d.Bytes!=uint32(len(p.Gzip))||d.Bytes==0||d.Bytes>maxPageTile||d.Features==0||d.Features>20000||d.WKBBytes==0||d.WKBBytes>4<<20||!validPageBounds(d.Bounds){return errors.New("invalid page descriptor")}
    sum:=sha256.Sum256(p.Gzip);if d.SHA!=hex.EncodeToString(sum[:]){return errors.New("page digest mismatch")}
    var h [pageHeaderBytes]byte
    binary.BigEndian.PutUint32(h[0:4],d.ID);binary.BigEndian.PutUint32(h[4:8],d.Features);binary.BigEndian.PutUint64(h[8:16],d.WKBBytes)
    for i,v:=range d.Bounds{binary.BigEndian.PutUint64(h[16+8*i:24+8*i],math.Float64bits(v))}
    binary.BigEndian.PutUint32(h[48:52],d.Bytes);copy(h[52:],sum[:])
    if _,err:=w.Write(h[:]);err!=nil{return err}
    _,err:=w.Write(p.Gzip);return err
}
func readPageRecord(r io.Reader,group string)(completePageRecord,error){
    var p completePageRecord;var h [pageHeaderBytes]byte
    if _,err:=io.ReadFull(r,h[:]);err!=nil{return p,err}
    d:=completePageDescriptor{ID:binary.BigEndian.Uint32(h[0:4]),Features:binary.BigEndian.Uint32(h[4:8]),WKBBytes:binary.BigEndian.Uint64(h[8:16]),Bytes:binary.BigEndian.Uint32(h[48:52]),SHA:hex.EncodeToString(h[52:])}
    for i:=range d.Bounds{d.Bounds[i]=math.Float64frombits(binary.BigEndian.Uint64(h[16+8*i:24+8*i]))}
    if d.Bytes==0||d.Bytes>maxPageTile||d.Features==0||d.Features>20000||d.WKBBytes==0||d.WKBBytes>4<<20||!validPageBounds(d.Bounds){return p,errors.New("invalid page descriptor")}
    raw:=make([]byte,d.Bytes);if _,err:=io.ReadFull(r,raw);err!=nil{return p,err}
    sum:=sha256.Sum256(raw);if d.SHA!=hex.EncodeToString(sum[:]){return p,errors.New("page digest mismatch")}
    expanded,err:=groupGunzip(raw);if err!=nil{return p,err};order,_,err:=groupFrames(expanded,map[string]bool{group:true});if err!=nil||len(order)!=1||order[0]!=group{return p,errors.New("invalid page frame")}
    return completePageRecord{d,raw},nil
}

// next returns one trusted SQL row at a time. No aggregate PBF is ever
// assembled, and no truncated prefix is a valid bundle. Empty parents are
// explicit count-zero bundles. The caller must delete any failed staging file.
func writeCompletePageBundle(w io.WriteSeeker,group string,next func()(completePageRow,bool,error))([]completePageDescriptor,error){
    if !groupName(group){return nil,errors.New("invalid page source")}
    if _,err:=w.Write([]byte(pageBundleMagic+"\x00\x00"));err!=nil{return nil,err}
    descriptors:=[]completePageDescriptor{};size:=7
    for {
        row,ok,err:=next();if err!=nil{return nil,err};if !ok{break}
        if len(descriptors)>=maxParentPages{return nil,pageStageError("parent_page_count",row,0,len(descriptors),size)}
        page,err:=pageRecord(row,group);if err!=nil{var f *pageStageFailure;if errors.As(err,&f){f.receipt.CompletedPages=len(descriptors);f.receipt.StagedBytes=size};return nil,err};d:=page.Descriptor
        if len(descriptors)>0&&d.ID<=descriptors[len(descriptors)-1].ID{return nil,pageStageError("page_order",row,len(page.Gzip),len(descriptors),size)}
        size+=pageHeaderBytes+len(page.Gzip);if size>maxPageBundleBytes{return nil,pageStageError("parent_staging_bytes",row,len(page.Gzip),len(descriptors),size)}
        if err=writePageRecord(w,page);err!=nil{return nil,err};descriptors=append(descriptors,d)
    }
    if _,err:=w.Seek(5,io.SeekStart);err!=nil{return nil,err}
    var n [2]byte;binary.BigEndian.PutUint16(n[:],uint16(len(descriptors)));if _,err:=w.Write(n[:]);err!=nil{return nil,err}
    if _,err:=w.Seek(0,io.SeekEnd);err!=nil{return nil,err}
    return descriptors,nil
}
func readCompletePageBundle(r io.Reader,group string,each func(completePageRecord)error)([]completePageDescriptor,error){
    if !groupName(group){return nil,errors.New("invalid page source")}
    limited:=&io.LimitedReader{R:r,N:maxPageBundleBytes+1}
    var h [7]byte;if _,err:=io.ReadFull(limited,h[:]);err!=nil{return nil,err}
    count:=int(binary.BigEndian.Uint16(h[5:]));if !bytes.Equal(h[:5],[]byte(pageBundleMagic))||count>maxParentPages{return nil,errors.New("invalid page bundle header")}
    descriptors:=make([]completePageDescriptor,0,count)
    for i:=0;i<count;i++{page,err:=readPageRecord(limited,group);if err!=nil{return nil,err};d:=page.Descriptor
        if i>0&&d.ID<=descriptors[i-1].ID{return nil,errors.New("page order or identity mismatch")}
        if each!=nil{if err=each(page);err!=nil{return nil,err}}
        descriptors=append(descriptors,d)
    }
    var extra [1]byte;n,err:=limited.Read(extra[:]);if n!=0||err!=io.EOF||limited.N==0{return nil,errors.New("page bundle trailing data or budget exceeded")}
    return descriptors,nil
}
