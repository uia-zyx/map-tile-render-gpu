// Same four-sample top-left and ordered premultiplied source-over as cpu_raster.rs.
// CUDA compiler must use --fmad=false; host oracle uses -ffp-contract=off.
#include <stddef.h>
#include <stdint.h>
#include <math.h>
#ifdef __CUDACC__
#define DEVICE __device__ __forceinline__
#else
#define DEVICE inline
#include <stdio.h>
#include <string.h>
#include <vector>
#endif
struct Vertex {
    float pos[2], color[4];
    uint8_t inside_color[4];
    uint32_t mask_id;
};
static_assert(sizeof(Vertex)==32 && offsetof(Vertex,color)==8 &&
              offsetof(Vertex,inside_color)==24 && offsetof(Vertex,mask_id)==28, "Rust Vertex layout");
struct Point {float x,y;};
DEVICE Point px(const Vertex& v) {return {(v.pos[0]+1.0f)*128.0f,(1.0f-v.pos[1])*128.0f};}
DEVICE float edge(Point a,Point b,Point p) {return (b.x-a.x)*(p.y-a.y)-(b.y-a.y)*(p.x-a.x);}
DEVICE bool test(Point a,Point b,Point p) {
    float e=edge(a,b,p);
    return e>0.0f || (e==0.0f && (b.y<a.y || (a.y==b.y && b.x>a.x)));
}
DEVICE void sample_pixel(const Vertex* vertices,const uint32_t* offsets,const uint32_t* refs,
                  const uint8_t* masks,float dst[4][4],int x,int y) {
    const int idx=y*256+x, bin=(y/16)*16+x/16;
    const float dx[4]={.375f,.875f,.125f,.625f},dy[4]={.125f,.375f,.625f,.875f};
    for(uint32_t r=offsets[bin];r<offsets[bin+1];++r) {
        const Vertex* t=vertices+refs[r]*3;
        Point a=px(t[0]),b=px(t[1]),c=px(t[2]);
        float area=edge(a,b,c);
        if(fabsf(area)<1e-8f) continue;
        if(area<0.0f) {Point p=b;b=c;c=p;}
        float alpha=t[0].color[3],src[4]={t[0].color[0]*alpha,t[0].color[1]*alpha,t[0].color[2]*alpha,alpha};
        if(t[0].mask_id) {
            float f=float(masks[(t[0].mask_id-1)*65536+idx])/255.0f;
            float ia=alpha*(float(t[0].inside_color[3])/255.0f);
            float inside[4]={float(t[0].inside_color[0])/255.0f*ia,float(t[0].inside_color[1])/255.0f*ia,
                             float(t[0].inside_color[2])/255.0f*ia,ia};
            for(int j=0;j<4;++j) src[j]=src[j]+(inside[j]-src[j])*f;
        }
        for(int k=0;k<4;++k) {
            Point p={float(x)+dx[k],float(y)+dy[k]};
            if(test(a,b,p)&&test(b,c,p)&&test(c,a,p)) {
                float inv=1.0f-src[3];
                for(int j=0;j<4;++j) dst[k][j]=src[j]+dst[k][j]*inv;
            }
        }
    }
}
DEVICE void resolve_pixel(const float dst[4][4],uint8_t* out,int idx) {
    for(int j=0;j<4;++j) {
        float v=(((dst[0][j]+dst[1][j])+dst[2][j])+dst[3][j])*.25f;
        out[idx*4+j]=(uint8_t)roundf(fminf(1.0f,fmaxf(0.0f,v))*255.0f);
    }
}
DEVICE void pixel(const Vertex* v,const uint32_t* o,const uint32_t* r,const uint8_t* m,uint8_t* out,int x,int y) {
    float dst[4][4]={{0}};
    sample_pixel(v,o,r,m,dst,x,y);
    resolve_pixel(dst,out,y*256+x);
}
// Keep full floating-point sample state across contiguous triangle chunks.
// Spatial mask and alpha order are unchanged; resolve exactly once at the end.
DEVICE void accumulated_pixel(const Vertex* v,const uint32_t* o,const uint32_t* r,
                              const uint8_t* m,float* state,uint8_t* out,uint32_t flags,int x,int y) {
    const int idx=y*256+x;
    float dst[4][4]={{0}};
    if(!(flags&1u)) for(int k=0;k<4;++k) for(int j=0;j<4;++j) dst[k][j]=state[idx*16+k*4+j];
    sample_pixel(v,o,r,m,dst,x,y);
    if(flags&2u) resolve_pixel(dst,out,idx);
    else for(int k=0;k<4;++k) for(int j=0;j<4;++j) state[idx*16+k*4+j]=dst[k][j];
}
#ifdef __CUDACC__
extern "C" __global__ void map_raster(const Vertex* v,const uint32_t* o,const uint32_t* r,
                                      const uint8_t* m,uint8_t* out) {
    int x=blockIdx.x*blockDim.x+threadIdx.x,y=blockIdx.y*blockDim.y+threadIdx.y;
    if(x<256&&y<256) pixel(v,o,r,m,out,x,y);
}
extern "C" __global__ void map_raster_accumulate(const Vertex* v,const uint32_t* o,const uint32_t* r,
                                                 const uint8_t* m,float* state,uint8_t* out,uint32_t flags) {
    int x=blockIdx.x*blockDim.x+threadIdx.x,y=blockIdx.y*blockDim.y+threadIdx.y;
    if(x<256&&y<256) accumulated_pixel(v,o,r,m,state,out,flags,x,y);
}
#else
// Test-only executable. Exact kernel arithmetic on host, not a server fallback.
// --stream reads a bounded sequence of frames, preserving the real sample state.
int main(int argc,char** argv) {
    bool streaming=argc==2 && strcmp(argv[1],"--stream")==0;
    if(argc>1&&!streaming)return 2;
    uint32_t count=1;
    if(streaming&&(fread(&count,4,1,stdin)!=1||count==0||count>64))return 2;
    std::vector<float> state(streaming?65536*16:0);
    std::vector<uint8_t> out(65536*4);
    for(uint32_t pass=0;pass<count;++pass){
    uint32_t n=0,nrefs=0,nmasks=0;
    if(fread(&n,4,1,stdin)!=1||fread(&nrefs,4,1,stdin)!=1||fread(&nmasks,4,1,stdin)!=1||
       n>4000000||nrefs>1000000||nmasks>8) return 2;
    std::vector<Vertex> v(n);
    std::vector<uint32_t> o(257),r(nrefs);
    std::vector<uint8_t> m(nmasks*65536);
    if(fread(v.data(),sizeof(Vertex),n,stdin)!=n||fread(o.data(),4,o.size(),stdin)!=o.size()||
       fread(r.data(),4,nrefs,stdin)!=nrefs||fread(m.data(),1,m.size(),stdin)!=m.size()) return 3;
    for(int y=0;y<256;++y) for(int x=0;x<256;++x) {
        if(streaming) accumulated_pixel(v.data(),o.data(),r.data(),m.data(),state.data(),out.data(),(pass==0?1u:0u)|(pass+1==count?2u:0u),x,y);
        else pixel(v.data(),o.data(),r.data(),m.data(),out.data(),x,y);
    }
    }
    return fwrite(out.data(),1,out.size(),stdout)==out.size()?0:4;
}
#endif
