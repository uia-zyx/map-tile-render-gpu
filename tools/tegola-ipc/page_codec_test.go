//go:build linux

package main

import (
 "bytes"
 "errors"
 "math/rand"
 "encoding/base64"
 "encoding/json"
 "os"
 "reflect"
 "strconv"
 "testing"
)
func TestCompletePageBundleStreamingAndFailClosed(t *testing.T){
 f,err:=os.CreateTemp(t.TempDir(),"pages");if err!=nil{t.Fatal(err)};defer f.Close()
 rows:=[]completePageRow{{ID:0,Features:1,WKBBytes:41,Bounds:[4]float64{-2,1,-1,2},Raw:fixtureFrame("l_aa",[]byte{0x18,1,0x22,3,9,0,0})},{ID:8,Features:1,WKBBytes:41,Bounds:[4]float64{1,1,2,2},Raw:fixtureFrame("l_aa",[]byte{0x18,1,0x22,3,9,2,2})}}
 next:=func()(completePageRow,bool,error){if len(rows)==0{return completePageRow{},false,nil};r:=rows[0];rows=rows[1:];return r,true,nil}
 desc,err:=writeCompletePageBundle(f,"l_aa",next);if err!=nil||len(desc)!=2{t.Fatal(desc,err)}
 if _,err=f.Seek(0,0);err!=nil{t.Fatal(err)}
 got,err:=readCompletePageBundle(f,"l_aa",nil);if err!=nil||!reflect.DeepEqual(got,desc){t.Fatal(got,err)}
 raw,err:=os.ReadFile(f.Name());if err!=nil{t.Fatal(err)};bad:=append([]byte{},raw...);bad[len(bad)-1]^=1
 if _,err=readCompletePageBundle(bytes.NewReader(bad),"l_aa",nil);err==nil{t.Fatal("corrupt page accepted")}
 if _,err=readCompletePageBundle(bytes.NewReader(raw[:len(raw)-1]),"l_aa",nil);err==nil{t.Fatal("incomplete page accepted")}
 if _,err=readCompletePageBundle(bytes.NewReader(append(raw,0)),"l_aa",nil);err==nil{t.Fatal("trailing data accepted")}
}
func TestActualPostGISSelectedCompletePageBundle(t *testing.T){
 path:=os.Getenv("RUSTMAP_ORIGINAL_PAGE_PROBE");if path==""{path="../../tests/fixtures/tegola-original-page-index.json"}
 input,err:=os.ReadFile(path);if err!=nil{t.Fatal(err)}
 var fixture struct{Pages []completePageDescriptor `json:"pages"`;Payloads map[string]string `json:"payloads"`}
 if err=json.Unmarshal(input,&fixture);err!=nil{t.Fatal(err)}
 rows:=[]completePageRow{};expected:=map[uint32][]byte{}
 for _,d:=range fixture.Pages{key:=fmtPageID(d.ID);encoded,ok:=fixture.Payloads[key];if !ok{continue};raw,err:=base64.StdEncoding.DecodeString(encoded);if err!=nil{t.Fatal(err)}
    original,err:=groupGunzip(raw);if err!=nil{t.Fatal(err)}
    rows=append(rows,completePageRow{ID:int64(d.ID),Features:int64(d.Features),WKBBytes:int64(d.WKBBytes),Bounds:d.Bounds,Raw:original});expected[d.ID]=original
 }
 if len(rows)!=6{t.Fatalf("expected six pages, got %d",len(rows))}
 f,err:=os.CreateTemp(t.TempDir(),"actual-pages");if err!=nil{t.Fatal(err)};defer f.Close()
 next:=func()(completePageRow,bool,error){if len(rows)==0{return completePageRow{},false,nil};r:=rows[0];rows=rows[1:];return r,true,nil}
 desc,err:=writeCompletePageBundle(f,"l_aa",next);if err!=nil{t.Fatal(err)}
 if _,err=f.Seek(0,0);err!=nil{t.Fatal(err)}
 got,err:=readCompletePageBundle(f,"l_aa",func(p completePageRecord)error{raw,err:=groupGunzip(p.Gzip);if err!=nil{return err};if !bytes.Equal(raw,expected[p.Descriptor.ID]){t.Fatal("actual page frame changed")};return nil})
 if err!=nil||!reflect.DeepEqual(got,desc){t.Fatal(got,err)}
 t.Logf("ACTUAL_POSTGIS_STAGED_PAGE_BUNDLE_PASS pages=%d",len(got))
}
func fmtPageID(v uint32)string{return strconv.FormatUint(uint64(v),10)}

func TestPageStageFailureWitnessPreservesExactLimits(t *testing.T){
 f,err:=os.CreateTemp(t.TempDir(),"stage-limit");if err!=nil{t.Fatal(err)};defer f.Close()
 raw:=fixtureFrame("l_aa",[]byte{0x18,1,0x22,3,9,0,0});row:=completePageRow{Features:1,WKBBytes:41,Bounds:[4]float64{-2,1,-1,2},Raw:raw};i:=0
 next:=func()(completePageRow,bool,error){if i>maxParentPages{return completePageRow{},false,nil};r:=row;r.ID=int64(i);i++;return r,true,nil}
 _,err=writeCompletePageBundle(f,"l_aa",next);var stage *pageStageFailure
 if !errors.As(err,&stage)||stage.receipt.Reason!="parent_page_count"||stage.receipt.CompletedPages!=maxParentPages||stage.receipt.PageID!=int64(maxParentPages)||stage.receipt.StagedBytes<=7{t.Fatalf("missing page count witness %#v",stage)}
 missing:=row;missing.Raw=nil;if _,err=pageRecord(missing,"l_aa");!errors.As(err,&stage)||stage.receipt.Reason!="page_missing_payload"||stage.receipt.ExpandedBytes!=0{t.Fatal("missing payload witness",err)}
 // New compiler witnesses distinguish source admission, missing input and a
 // broken MVT envelope. They never turn an incomplete page into valid data.
 oversized:=missing;oversized.MetricsKnown=true;oversized.WKBBytes=2<<20+41;oversized.LargestFeatureWKB=oversized.WKBBytes;oversized.OversizeFeatures=1
 if _,err=pageRecord(oversized,"l_aa");!errors.As(err,&stage)||stage.receipt.Reason!="page_feature_wkb_budget"||stage.receipt.LargestFeatureWKB!=oversized.WKBBytes{t.Fatal("oversize source witness",err)}
 absent:=missing;absent.MetricsKnown=true;absent.WKBBytes=0;absent.MissingFeatures=1
 if _,err=pageRecord(absent,"l_aa");!errors.As(err,&stage)||stage.receipt.Reason!="page_missing_geometry"{t.Fatal("missing source witness",err)}
 noMVT:=missing;noMVT.MetricsKnown=true;noMVT.LargestFeatureWKB=41
 if _,err=pageRecord(noMVT,"l_aa");!errors.As(err,&stage)||stage.receipt.Reason!="page_mvt_absent"{t.Fatal("missing MVT witness",err)}
 valid:=row;valid.MetricsKnown=true;valid.LargestFeatureWKB=41
 if _,err=pageRecord(valid,"l_aa");err!=nil{t.Fatal("valid source witness",err)}
 expanded:=row;expanded.Raw=make([]byte,maxPageExpanded+1);if _,err=pageRecord(expanded,"l_aa");!errors.As(err,&stage)||stage.receipt.Reason!="page_expanded_bytes"||stage.receipt.ExpandedBytes!=maxPageExpanded+1{t.Fatal("expanded page witness",err)}
 payload:=make([]byte,3<<20);rand.New(rand.NewSource(95)).Read(payload);compressed:=row;compressed.Raw=fixtureFrame("l_aa",payload)
 if _,err=pageRecord(compressed,"l_aa");!errors.As(err,&stage)||stage.receipt.Reason!="page_compressed_bytes"||stage.receipt.CompressedBytes<=maxPageTile{t.Fatal("compressed page witness",err)}
 t.Logf("PAGE_STAGE_DIAGNOSTIC_LIMITS_PASS compressed=%d expanded=%d",stage.receipt.CompressedBytes,stage.receipt.ExpandedBytes)
}
