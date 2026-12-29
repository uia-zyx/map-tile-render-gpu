use map_tile_render_gpu::ffi::*;
use serde_json::json;
use std::ptr;

fn renderer() -> u64 {
    let mut id = 0;
    assert_eq!(unsafe { rustmap_v1_renderer_create(0, &mut id) }, 0);
    assert_ne!(id, 0);
    id
}
fn scene(r: u64) -> u64 {
    let mut out = 0;
    let data = br#"{"type":"Point","coordinates":[0,0]}"#;
    assert_eq!(unsafe { rustmap_v1_scene_load(r, data.as_ptr(), data.len(), &mut out) }, 0);
    out
}
fn request(id:u64) -> Vec<u8> {
    serde_json::to_vec(&json!([{"scene":id,"style":{"point":[1,0,0,1],"radius":10}}])).unwrap()
}
fn error() -> String {
    let len = unsafe { rustmap_v1_last_error(ptr::null_mut(), 0) };
    let mut bytes=vec![0;len];
    assert_eq!(unsafe { rustmap_v1_last_error(bytes.as_mut_ptr(),len) },len);
    assert_eq!(bytes.pop(),Some(0));
    String::from_utf8(bytes).unwrap()
}
fn render(r: u64, s: u64) -> Vec<u8> {
    let req=request(s);
    let mut b=RustMapBuffer{id:0,len:0};
    assert_eq!(unsafe { rustmap_v1_render(r,0,0,0,1,req.as_ptr(),req.len(),&mut b) },0, "{}",error());
    assert_eq!(b.len,256*256*4);
    let mut bytes=vec![42;b.len];
    assert_eq!(unsafe { rustmap_v1_buffer_copy(r,b.id,bytes.as_mut_ptr(),b.len-1) },1);
    assert!(error().contains("too small"));
    assert!(bytes.iter().all(|v|*v==42));
    assert_eq!(unsafe { rustmap_v1_buffer_copy(r,b.id,bytes.as_mut_ptr(),b.len) },0);
    assert_eq!(rustmap_v1_buffer_destroy(r,b.id),0);
    assert_eq!(rustmap_v1_buffer_destroy(r,b.id),1);
    assert_eq!(&bytes[(128*256+128)*4..(128*256+128)*4+4], &[255,0,0,255]);
    bytes
}
#[test]
fn ffi_reuses_indexes_and_validates_ownership_and_memory() {
    assert_eq!(rustmap_v1_abi_version(),1);
    let mut out=99;
    assert_eq!(unsafe { rustmap_v1_renderer_create(99,&mut out) },1);
    assert_eq!(out,0);
    assert!(error().contains("unknown SDK backend"));
    assert_eq!(unsafe { rustmap_v1_renderer_create(0,ptr::null_mut()) },1);
    let a=renderer();
    let b=renderer();
    let sa=scene(a);
    let sb=scene(b);
    let plus=render(a,sa);
    assert_eq!(plus,render(a,sa));
    assert_eq!(plus,render(b,sb));
    let req=request(sa);
    let mut result=RustMapBuffer{id:99,len:99};
    assert_eq!(unsafe { rustmap_v1_render(b,0,0,0,0,req.as_ptr(),req.len(),&mut result) },1);
    assert!(error().contains("scene handle"));
    assert_eq!((result.id,result.len),(0,0));
    assert_eq!(unsafe { rustmap_v1_render(a,256,0,0,0,req.as_ptr(),req.len(),&mut result) },1);
    assert_eq!((result.id,result.len),(0,0));
    assert_eq!(unsafe { rustmap_v1_scene_load(a,ptr::null(),5,&mut out) },1);
    assert_eq!(out,0);
    assert_eq!(rustmap_v1_scene_destroy(a,sa),0);
    assert_eq!(rustmap_v1_scene_destroy(a,sa),1);
    assert_eq!(rustmap_v1_renderer_destroy(a),0);
    assert_eq!(rustmap_v1_renderer_destroy(a),1);
    assert_eq!(rustmap_v1_renderer_destroy(b),0);
}

#[test]
fn ffi_contexts_concurrent_and_errors_thread_local() {
    let contexts=(0..4).map(|_|{let r=renderer();(r,scene(r))}).collect::<Vec<_>>();
    let threads=contexts.into_iter().map(|(r,s)|std::thread::spawn(move || {
        assert_eq!(rustmap_v1_scene_destroy(r,0),1);
        assert!(error().contains("scene handle"));
        let rgba=render(r,s);
        assert_eq!(rustmap_v1_renderer_destroy(r),0);
        rgba
    })).collect::<Vec<_>>();
    let results=threads.into_iter().map(|t|t.join().unwrap()).collect::<Vec<_>>();
    assert!(results.windows(2).all(|p|p[0]==p[1]));
}

#[cfg(not(feature="sdk-gdal"))]
#[test]
fn raster_symbol_reports_disabled_feature_without_fallback() {
    let r=renderer();
    let path=b"not-a-raster.tif";
    let mut out=99;
    assert_eq!(unsafe{rustmap_v1_raster_load(r,path.as_ptr(),path.len(),&mut out)},1);
    assert_eq!(out,0);
    assert!(error().contains("sdk-gdal feature"));
    assert_eq!(rustmap_v1_renderer_destroy(r),0);
}
