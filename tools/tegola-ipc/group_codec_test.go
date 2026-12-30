//go:build linux

package main

import (
    "bytes"
    "crypto/sha256"
    "encoding/binary"
    "testing"
    "os"
    "math/rand"
)
func fixtureFrame(name string,feature []byte)[]byte{
    var layer []byte
    layer=append(layer,0x0a);layer=binary.AppendUvarint(layer,uint64(len(name)));layer=append(layer,[]byte(name)...)
    if len(feature)>0{layer=append(layer,0x12);layer=binary.AppendUvarint(layer,uint64(len(feature)));layer=append(layer,feature...)}
    layer=append(layer,0x78,2)
    raw:=[]byte{0x1a};raw=binary.AppendUvarint(raw,uint64(len(layer)));return append(raw,layer...)
}
func TestGroupBundlePreservesExactFramesAndEmptyShard(t *testing.T){
    a:=fixtureFrame("l_aa",[]byte{0x18,1,0x22,3,9,0,0})
    b:=fixtureFrame("l_bb",[]byte{0x18,1,0x22,3,9,2,2})
    raw:=append(append([]byte{},b...),a...)
    compressed,err:=groupGzip(raw);if err!=nil{t.Fatal(err)}
    result,err:=splitGroupBundle(compressed,[]string{"l_aa","l_bb","l_cc"});if err!=nil{t.Fatal(err)}
    if result.rawSHA!=sha256.Sum256(raw)||len(result.shards)!=3||result.shards[0].name!="l_bb"||result.shards[1].name!="l_aa"||result.shards[2].name!="l_cc"{t.Fatal("raw frame order or empty group lost")}
    packed,err:=result.pack();if err!=nil{t.Fatal(err)}
    if path:=os.Getenv("RUSTMAP_GROUP_BUNDLE_FIXTURE");path!=""{if err=os.WriteFile(path,packed,0600);err!=nil{t.Fatal(err)}}
    decoded,err:=unpackGroupBundle(packed);if err!=nil{t.Fatal(err)}
    if len(decoded.receipts())!=3{t.Fatal("receipt count")}
    for i,expected:=range [][]byte{b,a,nil}{data,err:=groupGunzip(decoded.shards[i].gzip);if err!=nil||!bytes.Equal(data,expected){t.Fatal("exact frame bytes differ",i,err)}}
    for _,selection:=range [][]string{{"l_aa"},{"l_aa","l_aa","l_bb"},{"l_aa","l_bb","../bad"}}{if _,err=splitGroupBundle(compressed,selection);err==nil{t.Fatal("invalid group selection accepted",selection)}}
    bad:=append([]byte{},packed...);bad[5]^=1;if _,err=unpackGroupBundle(bad);err==nil{t.Fatal("aggregate digest mismatch accepted")}
    bad=append([]byte{},packed...);bad[len(bad)-1]^=1;if _,err=unpackGroupBundle(bad);err==nil{t.Fatal("shard CRC corruption accepted")}
    if _,err=unpackGroupBundle(append(packed,0));err==nil{t.Fatal("bundle trailing data accepted")}
    duplicate,_:=groupGzip(append(a,a...));if _,err=splitGroupBundle(duplicate,[]string{"l_aa"});err==nil{t.Fatal("duplicate top-level layer accepted")}
    wrong,_:=groupGzip(append([]byte{0x08,1},raw...));if _,err=splitGroupBundle(wrong,[]string{"l_aa","l_bb"});err==nil{t.Fatal("non-layer top-level field accepted")}
}

func TestOversizedUnionDiagnosticRetainsIndividualGroupSizes(t *testing.T){
    rng:=rand.New(rand.NewSource(42));names:=[]string{"l_aa","l_bb","l_cc","l_dd"};var frames [][]byte;var raw []byte
    for _,name:=range names[:3]{payload:=make([]byte,1<<20);if _,err:=rng.Read(payload);err!=nil{t.Fatal(err)};frame:=fixtureFrame(name,payload);frames=append(frames,frame);raw=append(raw,frame...)}
    union,err:=groupGzip(raw);if err!=nil{t.Fatal(err)};if len(union)<=maxTile{t.Fatal("fixture must exceed ordinary union cap")}
    if _,err=splitGroupBundle(union,names);err==nil{t.Fatal("ordinary publication budget was relaxed")}
    got,err:=inspectGroupSizes(union,names);if err!=nil||len(got)!=4{t.Fatal(got,err)}
    for i,frame:=range frames{encoded,err:=groupGzip(frame);if err!=nil{t.Fatal(err)};if got[i].Group!=names[i]||got[i].ExpandedBytes!=len(frame)||got[i].CompressedBytes!=len(encoded)||len(encoded)>maxTile{t.Fatal("exact group size mismatch",got[i])}}
    if got[3].Group!=names[3]||got[3].CompressedBytes!=0||got[3].ExpandedBytes!=0{t.Fatal("empty selected group absent")}
    dup,err:=groupGzip(append(append([]byte{},frames[0]...),frames[0]...));if err!=nil{t.Fatal(err)};if _,err=inspectGroupSizes(dup,names);err==nil{t.Fatal("duplicate diagnostic source accepted")}
    extra:=append(append([]byte{},union...),union...);if _,err=inspectGroupSizes(extra,names);err==nil{t.Fatal("trailing gzip member accepted")}
    t.Logf("oversized aggregate gzip=%d, independent exact per-group sizes %v",len(union),got)
}

func TestSingleOversizedGroupDiagnosticStreamsFrameAndCountsFeatures(t *testing.T){
    rng:=rand.New(rand.NewSource(84));payload:=make([]byte,9<<20);if _,err:=rng.Read(payload);err!=nil{t.Fatal(err)}
    raw:=fixtureFrame("l_aa",payload);encoded,err:=groupGzip(raw);if err!=nil{t.Fatal(err)}
    if len(encoded)<=maxTile||len(raw)<=maxExpanded{t.Fatal("fixture must exceed both wire budgets")}
    got,err:=inspectSingleGroupSize(encoded,"l_aa");if err!=nil{t.Fatal(err)}
    if got.Group!="l_aa"||got.CompressedBytes!=len(encoded)||got.ExpandedBytes!=len(raw)||got.Features!=1{t.Fatal("single group diagnostic mismatch",got)}
    if _,err=inspectSingleGroupSize(encoded,"l_bb");err==nil{t.Fatal("unknown group accepted")}
    if _,err=inspectSingleGroupSize(encoded[:len(encoded)-8],"l_aa");err==nil{t.Fatal("truncated gzip accepted")}
    if _,err=splitGroupBundle(encoded,[]string{"l_aa"});err==nil{t.Fatal("publication limit changed")}
    t.Logf("single oversized group gzip=%d expanded=%d features=%d",got.CompressedBytes,got.ExpandedBytes,got.Features)
}
