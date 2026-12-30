//go:build linux

package main

import (
 "bytes"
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
    rows=append(rows,completePageRow{int64(d.ID),int64(d.Features),int64(d.WKBBytes),d.Bounds,original});expected[d.ID]=original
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
