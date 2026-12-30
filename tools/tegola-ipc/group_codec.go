//go:build linux

package main

// Bounded framing only: the Rust native MVT validator remains authoritative
// for geometry, properties and declared predicates. Preserve each exact
// top-level protobuf layer record; never decode/re-encode its features.
import (
    "bytes"
    "bufio"
    "compress/gzip"
    "crypto/sha256"
    "encoding/binary"
    "encoding/hex"
    "errors"
    "io"
)

const groupBundleMagic = "RMSG1"
const groupMaxBundle = maxTile + 16*1024

type groupShard struct {
    name string
    gzip []byte
}
type groupBundle struct {
    rawSHA [32]byte
    shards []groupShard
}
type groupReceipt struct {
    Group string `json:"group"`
    Bytes int `json:"bytes"`
    SHA string `json:"sha256"`
}

func groupName(name string) bool {return len(name)>2&&len(name)<=128&&layerPattern.MatchString(name)}

func takeWire(b []byte)(field uint64,wire uint64,body []byte,rest []byte,err error){
    n,k:=binary.Uvarint(b)
    if k<=0||n>>3==0||n>>3>=1<<29{return 0,0,nil,nil,errors.New("invalid protobuf tag")}
    field=n>>3;wire=n&7;b=b[k:]
    switch wire {
    case 0:
        _,k=binary.Uvarint(b)
        if k<=0{return 0,0,nil,nil,errors.New("invalid protobuf varint")}
        return field,wire,b[:k],b[k:],nil
    case 1:k=8
    case 5:k=4
    case 2:
        size,m:=binary.Uvarint(b)
        if m<=0||size>uint64(len(b)-m){return 0,0,nil,nil,errors.New("invalid protobuf length")}
        b=b[m:];k=int(size)
    default:return 0,0,nil,nil,errors.New("invalid protobuf wire type")
    }
    if k>len(b){return 0,0,nil,nil,errors.New("truncated protobuf field")}
    return field,wire,b[:k],b[k:],nil
}
func layerFrameName(layer []byte)(string,error){
    name:="";seen:=false
    for len(layer)>0{
        field,wire,value,rest,err:=takeWire(layer);if err!=nil{return "",err};layer=rest
        if field==1{if seen||wire!=2||!groupName(string(value)){return "",errors.New("invalid layer name")};name=string(value);seen=true}
    }
    if !seen{return "",errors.New("missing layer name")};return name,nil
}
func groupFrames(raw []byte,allowed map[string]bool)([]string,map[string][]byte,error){
    if len(raw)>maxExpanded{return nil,nil,errors.New("expanded budget")}
    order:=[]string{};frames:=map[string][]byte{}
    for len(raw)>0{
        before:=raw
        field,wire,body,rest,err:=takeWire(raw)
        if err!=nil||field!=3||wire!=2{return nil,nil,errors.New("invalid top level MVT frame")}
        name,err:=layerFrameName(body);if err!=nil||!allowed[name]||frames[name]!=nil{return nil,nil,errors.New("unexpected or repeated source group")}
        frames[name]=before[:len(before)-len(rest)];order=append(order,name);raw=rest
        if len(order)>maxProjectLayers{return nil,nil,errors.New("group count budget")}
    }
    return order,frames,nil
}
func groupGunzip(raw []byte)([]byte,error){
    if len(raw)>maxTile||len(raw)<2{return nil,errors.New("compressed budget")}
    input:=bytes.NewReader(raw);reader,err:=gzip.NewReader(input);if err!=nil{return nil,err}
    defer reader.Close();reader.Multistream(false)
    out,err:=io.ReadAll(io.LimitReader(reader,maxExpanded+1))
    if err!=nil||len(out)>maxExpanded||input.Len()!=0{return nil,errors.New("invalid or excessive gzip")}
    return out,nil
}
func groupGzip(raw []byte)([]byte,error){
    var out bytes.Buffer;g:=gzip.NewWriter(&out)
    if _,err:=g.Write(raw);err!=nil{return nil,err}
    if err:=g.Close();err!=nil{return nil,err}
    return out.Bytes(),nil
}
func splitGroupBundle(encoded []byte,groupNames []string)(groupBundle,error){
    var result groupBundle
    if len(groupNames)==0||len(groupNames)>maxProjectLayers{return result,errors.New("invalid group count")}
    allowed:=map[string]bool{}
    for _,n:=range groupNames{if !groupName(n)||allowed[n]{return result,errors.New("invalid group selection")};allowed[n]=true}
    raw,err:=groupGunzip(encoded);if err!=nil{return result,err}
    result.rawSHA=sha256.Sum256(raw)
    order,frames,err:=groupFrames(raw,allowed);if err!=nil{return result,err}
    // An empty ST_AsMVT result is an explicit empty authorized shard.
    for _,n:=range groupNames{if frames[n]==nil{order=append(order,n)}}
    size:=0
    for _,n:=range order{
        compressed,err:=groupGzip(frames[n]);if err!=nil{return result,err}
        size+=len(compressed);if size>maxTile{return result,errors.New("sum compressed group budget")}
        result.shards=append(result.shards,groupShard{n,compressed})
    }
    return result,nil
}
// RMSG1 | raw aggregate SHA256 (32) | count u16 BE |
// [name length u16 BE | name | gzip length u32 BE | exact gzip bytes].
func (b groupBundle) pack()([]byte,error){
    if len(b.shards)==0||len(b.shards)>maxProjectLayers{return nil,errors.New("invalid group count")}
    var out bytes.Buffer;out.WriteString(groupBundleMagic);out.Write(b.rawSHA[:])
    _=binary.Write(&out,binary.BigEndian,uint16(len(b.shards)))
    sum:=0;seen:=map[string]bool{}
    for _,s:=range b.shards{
        if !groupName(s.name)||seen[s.name]||len(s.gzip)==0{return nil,errors.New("invalid group record")};seen[s.name]=true
        sum+=len(s.gzip);if sum>maxTile{return nil,errors.New("sum compressed group budget")}
        _=binary.Write(&out,binary.BigEndian,uint16(len(s.name)));out.WriteString(s.name)
        _=binary.Write(&out,binary.BigEndian,uint32(len(s.gzip)));out.Write(s.gzip)
    }
    if out.Len()>groupMaxBundle{return nil,errors.New("group bundle size budget")}
    return out.Bytes(),nil
}
func unpackGroupBundle(raw []byte)(groupBundle,error){
    var b groupBundle
    if len(raw)<39||len(raw)>groupMaxBundle||string(raw[:5])!=groupBundleMagic{return b,errors.New("invalid group bundle header")}
    copy(b.rawSHA[:],raw[5:37]);count:=int(binary.BigEndian.Uint16(raw[37:39]));raw=raw[39:]
    if count==0||count>maxProjectLayers{return b,errors.New("invalid group count")}
    sum:=0;expanded:=0;seen:=map[string]bool{};hash:=sha256.New()
    for i:=0;i<count;i++{
        if len(raw)<2{return b,errors.New("truncated group name")}
        n:=int(binary.BigEndian.Uint16(raw[:2]));raw=raw[2:]
        if n>len(raw)||n>128||n==0{return b,errors.New("invalid group name length")}
        name:=string(raw[:n]);raw=raw[n:]
        if !groupName(name)||seen[name]||len(raw)<4{return b,errors.New("invalid group entry")};seen[name]=true
        size:=int(binary.BigEndian.Uint32(raw[:4]));raw=raw[4:]
        if size<=0||size>len(raw)||size>maxTile{return b,errors.New("invalid group byte length")}
        sum+=size;if sum>maxTile{return b,errors.New("sum compressed group budget")}
        encoded:=raw[:size];raw=raw[size:]
        payload,err:=groupGunzip(encoded);if err!=nil{return b,err}
        expanded+=len(payload);if expanded>maxExpanded{return b,errors.New("sum expanded group budget")}
        order,_,err:=groupFrames(payload,map[string]bool{name:true})
        if err!=nil||len(order)>1{return b,errors.New("bad shard frame")}
        hash.Write(payload);b.shards=append(b.shards,groupShard{name,encoded})
    }
    if len(raw)!=0||!bytes.Equal(hash.Sum(nil),b.rawSHA[:]){return b,errors.New("group bundle aggregate identity mismatch")}
    return b,nil
}
func (b groupBundle) receipts()[]groupReceipt{
    out:=make([]groupReceipt,0,len(b.shards))
    for _,s:=range b.shards{digest:=sha256.Sum256(s.gzip);out=append(out,groupReceipt{s.name,len(s.gzip),hex.EncodeToString(digest[:])})};return out
}

// Diagnostics only: inspect a failed multi-group union one frame at a time.
// This neither relaxes tile limits nor creates a staging/publication receipt.
// The largest per-frame allocation remains the existing expanded tile cap;
// cumulative work is capped by the existing 32 MiB project admission.
type groupSizeDiagnostic struct {
    Group string `json:"group"`
    CompressedBytes int `json:"compressed_bytes"`
    ExpandedBytes int `json:"expanded_bytes"`
    Features int `json:"features,omitempty"`
}
type byteCounter int
func(c *byteCounter)Write(p []byte)(int,error){*c+=byteCounter(len(p));return len(p),nil}
func readFrameVarint(r *bufio.Reader)(uint64,[]byte,error){
    var raw [10]byte
    for i:=range raw{b,err:=r.ReadByte();if err!=nil{if i==0{return 0,nil,err};return 0,nil,io.ErrUnexpectedEOF};raw[i]=b
        if b<128{v,n:=binary.Uvarint(raw[:i+1]);if n<=0{return 0,nil,errors.New("invalid group diagnostic varint")};return v,append([]byte(nil),raw[:i+1]...),nil}}
    return 0,nil,errors.New("invalid group diagnostic varint")
}
func inspectGroupSizes(encoded []byte,names []string)([]groupSizeDiagnostic,error){
    const workLimit=32<<20
    if len(names)<2||len(names)>maxProjectLayers||len(encoded)>workLimit||len(encoded)>maxTile*len(names){return nil,errors.New("group diagnostic input budget")}
    allowed:=map[string]bool{};for _,name:=range names{if !groupName(name)||allowed[name]{return nil,errors.New("group diagnostic selection")};allowed[name]=true}
    input:=bytes.NewReader(encoded);gz,err:=gzip.NewReader(input);if err!=nil{return nil,err};defer gz.Close();gz.Multistream(false)
    r:=bufio.NewReader(gz);seen:=map[string]bool{};sizes:=[]groupSizeDiagnostic{};total:=0
    for {
        tag,prefix,err:=readFrameVarint(r);if err==io.EOF{break};if err!=nil||tag!=26{return nil,errors.New("invalid group diagnostic frame")}
        size,lengthPrefix,err:=readFrameVarint(r);header:=len(prefix)+len(lengthPrefix)
        if err!=nil||header>workLimit-total||size>uint64(maxExpanded-header)||size>uint64(workLimit-total-header){return nil,errors.New("group diagnostic expanded budget")}
        frame:=make([]byte,header+int(size));copy(frame,prefix);copy(frame[len(prefix):],lengthPrefix)
        if _,err=io.ReadFull(r,frame[header:]);err!=nil{return nil,err};total+=len(frame)
        name,err:=layerFrameName(frame[header:]);if err!=nil||!allowed[name]||seen[name]{return nil,errors.New("unexpected group diagnostic frame")};seen[name]=true
        var count byteCounter;w:=gzip.NewWriter(&count);if _,err=w.Write(frame);err!=nil{return nil,err};if err=w.Close();err!=nil{return nil,err}
        sizes=append(sizes,groupSizeDiagnostic{name,int(count),len(frame),0})
    }
    if input.Len()!=0{return nil,errors.New("unexpected extra group diagnostic gzip member")}
    for _,name:=range names{if !seen[name]{sizes=append(sizes,groupSizeDiagnostic{name,0,0,0})}}
    return sizes,nil
}

// A single oversized group cannot be sent through the ordinary splitter.
// Read its field framing without allocating the giant layer/frame. Report
// exact compressed and expanded bytes + feature records, but never publish.
func inspectSingleGroupSize(encoded []byte,name string)(groupSizeDiagnostic,error){
    const workLimit=32<<20
    var out groupSizeDiagnostic
    if !groupName(name)||len(encoded)>workLimit{return out,errors.New("single group diagnostic input budget")}
    input:=bytes.NewReader(encoded);gz,err:=gzip.NewReader(input);if err!=nil{return out,err};defer gz.Close();gz.Multistream(false)
    outer:=bufio.NewReader(gz);tag,tagBytes,err:=readFrameVarint(outer);if err!=nil||tag!=26{return out,errors.New("invalid single group diagnostic frame")}
    size,lengthBytes,err:=readFrameVarint(outer);header:=len(tagBytes)+len(lengthBytes)
    if err!=nil||size>uint64(workLimit-header){return out,errors.New("single group diagnostic expanded budget")}
    limited:=&io.LimitedReader{R:outer,N:int64(size)};body:=bufio.NewReader(limited);seenName:=false;features:=0
    for {
        k,_,err:=readFrameVarint(body);if err==io.EOF{break};if err!=nil||k>>3==0||k>>3>=1<<29{return out,errors.New("invalid single group diagnostic field")}
        field,wire:=k>>3,k&7
        if field==1&&wire!=2{return out,errors.New("invalid single group diagnostic name")}
        if field==2&&wire!=2{return out,errors.New("invalid single group diagnostic feature")}
        switch wire{
        case 0:if _,_,err=readFrameVarint(body);err!=nil{return out,err}
        case 1:if _,err=io.CopyN(io.Discard,body,8);err!=nil{return out,err}
        case 5:if _,err=io.CopyN(io.Discard,body,4);err!=nil{return out,err}
        case 2:
            n,_,err:=readFrameVarint(body);if err!=nil||n>size{return out,errors.New("invalid single group diagnostic length")}
            if field==1{if seenName||n>128||n==0{return out,errors.New("invalid single group diagnostic name")};v:=make([]byte,int(n));if _,err=io.ReadFull(body,v);err!=nil{return out,err};if string(v)!=name{return out,errors.New("unexpected single group diagnostic name")};seenName=true
            }else{if _,err=io.CopyN(io.Discard,body,int64(n));err!=nil{return out,err};if field==2{features++}}
        default:return out,errors.New("invalid single group diagnostic wire")
        }
    }
    if !seenName||limited.N!=0{return out,errors.New("truncated single group diagnostic frame")}
    if _,err=outer.ReadByte();err!=io.EOF||input.Len()!=0{return out,errors.New("unexpected single group diagnostic trailing data")}
    return groupSizeDiagnostic{name,len(encoded),header+int(size),features},nil
}
