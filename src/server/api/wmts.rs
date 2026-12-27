//! Read-only map tile protocols. A published layer is an existing, visible,
//! nonzero-opacity saved layer with at least one eligible native XYZ zoom.
//! No vector export, alternate styles, arbitrary SQL, or extra render path.
use super::*;
use axum::{extract::{RawQuery,rejection::QueryRejection},http::HeaderMap};
use serde_json::{json,Value};
use map_tile_render_gpu::tile::ORIGIN;

const MATRIX:&str="WebMercatorQuad";
const CRS:&str="http://www.opengis.net/def/crs/EPSG/0/3857";
const CRS_URN:&str="urn:ogc:def:crs:EPSG::3857";
pub(super) type Kvp=Result<Query<Vec<(String,String)>>,QueryRejection>;
fn eligible(l:&Layer,z:u8)->bool {
    l.cfg.visible && l.cfg.opacity>0. && (l.cfg.min_zoom..=l.cfg.max_zoom).contains(&z)
        && l.cfg.scale_range().includes(scale_visibility::xyz(z))
}
fn published(l:&Layer)->bool {(0..=MAX_ZOOM).any(|z|eligible(l,z))}
fn layer<'a>(s:&'a Shared,id:&str)->Option<(usize,&'a Layer)> {
    let i=*s.ids.get(id)?;
    let l=&s.layers[i];
    published(l).then_some((i,l))
}
fn xml(s:&str)->String {
    s.chars().filter(|c|matches!(*c,'\u{9}'|'\u{A}'|'\u{D}'|'\u{20}'..='\u{D7FF}'|'\u{E000}'..='\u{FFFD}'|'\u{10000}'..='\u{10FFFF}'))
        .collect::<String>().replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;").replace('"',"&quot;").replace('\'',"&apos;")
}
fn no_store(mut r:Response)->Response {
    r.headers_mut().insert(header::CACHE_CONTROL,header::HeaderValue::from_static("no-store"));
    r
}
fn xml_response(body:String,status:StatusCode)->Response {
    xml_response_type(body,status,"application/xml; charset=utf-8")
}
fn xml_response_type(body:String,status:StatusCode,mime:&'static str)->Response {
    (status,[(header::CONTENT_TYPE,mime),(header::CACHE_CONTROL,"no-store")],body).into_response()
}
pub(crate) fn exception(code:&str,locator:&str,message:&str,status:StatusCode)->Response {
    xml_response(format!(r#"<?xml version="1.0" encoding="UTF-8"?><ows:ExceptionReport xmlns:ows="http://www.opengis.net/ows/1.1" version="1.0.0" xml:lang="en"><ows:Exception exceptionCode="{code}" locator="{locator}"><ows:ExceptionText>{}</ows:ExceptionText></ows:Exception></ows:ExceptionReport>"#,xml(message)),status)
}
pub(super) fn scope_wmts_error(err:ApiError)->Response{
    exception("InvalidParameterValue","PROJECT","Unknown or unavailable saved project",err.0)
}
pub(super) fn scope_ogc_error(err:ApiError)->Response{
    ogc_error(err.0,"Unknown or unavailable saved project")
}
fn invalid(locator:&str,message:&str)->Response {
    exception("InvalidParameterValue",locator,message,StatusCode::BAD_REQUEST)
}
fn missing(locator:&str)->Response {
    exception("MissingParameterValue",locator,"Required request parameter missing",StatusCode::BAD_REQUEST)
}
fn capabilities(s:&Shared,endpoint:&str,mime:&'static str)->Response {
    let endpoint=xml(endpoint);
    let mut contents=String::new();
    for l in s.layers.iter().filter(|l|published(l)) {
        let limits=(0..=MAX_ZOOM).filter(|z|eligible(l,*z)).map(|z|{
            let max=(1u32<<z)-1;
            format!("<TileMatrixLimits><TileMatrix>{z}</TileMatrix><MinTileRow>0</MinTileRow><MaxTileRow>{max}</MaxTileRow><MinTileCol>0</MinTileCol><MaxTileCol>{max}</MaxTileCol></TileMatrixLimits>")
        }).collect::<String>();
        contents.push_str(&format!(r#"<Layer><ows:Title>{}</ows:Title><ows:Identifier>{}</ows:Identifier><Style isDefault="true"><ows:Title>Saved style</ows:Title><ows:Identifier>default</ows:Identifier></Style><Format>image/png</Format><TileMatrixSetLink><TileMatrixSet>{MATRIX}</TileMatrixSet><TileMatrixSetLimits>{limits}</TileMatrixSetLimits></TileMatrixSetLink></Layer>"#,xml(&l.cfg.title),xml(&l.cfg.id)));
    }
    let matrices=(0..=MAX_ZOOM).map(|z|{
        let n=1u32<<z;let scale=scale_visibility::xyz(z);
        format!(r#"<TileMatrix><ows:Identifier>{z}</ows:Identifier><ScaleDenominator>{scale:.15}</ScaleDenominator><TopLeftCorner>{} {ORIGIN}</TopLeftCorner><TileWidth>{SIZE}</TileWidth><TileHeight>{SIZE}</TileHeight><MatrixWidth>{n}</MatrixWidth><MatrixHeight>{n}</MatrixHeight></TileMatrix>"#,-ORIGIN)
    }).collect::<String>();
    contents.push_str(&format!(r#"<TileMatrixSet><ows:Identifier>{MATRIX}</ows:Identifier><ows:BoundingBox crs="{CRS_URN}"><ows:LowerCorner>{neg} {neg}</ows:LowerCorner><ows:UpperCorner>{ORIGIN} {ORIGIN}</ows:UpperCorner></ows:BoundingBox><ows:SupportedCRS>{CRS_URN}</ows:SupportedCRS><WellKnownScaleSet>urn:ogc:def:wkss:OGC:1.0:GoogleMapsCompatible</WellKnownScaleSet>{matrices}</TileMatrixSet>"#,neg=-ORIGIN));
    let ops=["GetCapabilities","GetTile"].iter().map(|op|format!(r#"<ows:Operation name="{op}"><ows:DCP><ows:HTTP><ows:Get xlink:href="{endpoint}?"><ows:Constraint name="GetEncoding"><ows:AllowedValues><ows:Value>KVP</ows:Value></ows:AllowedValues></ows:Constraint></ows:Get></ows:HTTP></ows:DCP></ows:Operation>"#)).collect::<String>();
    // Matrix bounds describe the grid, not the extent of the underlying layer.
    // Unknown data coverage is intentionally not invented.
    let abstract_text=xml(s.attribution.as_deref().unwrap_or("Saved map tiles"));
    xml_response_type(format!(r#"<?xml version="1.0" encoding="UTF-8"?><Capabilities xmlns="http://www.opengis.net/wmts/1.0" xmlns:ows="http://www.opengis.net/ows/1.1" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:schemaLocation="http://www.opengis.net/wmts/1.0 https://schemas.opengis.net/wmts/1.0/wmtsGetCapabilities_response.xsd" version="1.0.0"><ows:ServiceIdentification><ows:Title>Map Tile Studio</ows:Title><ows:Abstract>{abstract_text}</ows:Abstract><ows:ServiceType>OGC WMTS</ows:ServiceType><ows:ServiceTypeVersion>1.0.0</ows:ServiceTypeVersion></ows:ServiceIdentification><ows:OperationsMetadata>{ops}</ows:OperationsMetadata><Contents>{contents}</Contents></Capabilities>"#),StatusCode::OK,mime)
}
pub(super) async fn wmts(State(s):State<Shared>,headers:HeaderMap,q:Kvp)->Response {
    wmts_at(s,q,&headers,"").await
}
pub(super) async fn wmts_at(s:Shared,q:Kvp,headers:&HeaderMap,prefix:&str)->Response {
    let Ok(Query(q))=q else{return invalid("REQUEST","Invalid URL query");};
    let mut params=HashMap::new();
    if q.len()>24{return invalid("REQUEST","Too many parameters");}
    for (k,v) in q {
        if k.len()>64||v.len()>1024||params.insert(k.to_ascii_uppercase(),v).is_some(){
            return invalid("REQUEST","Invalid or duplicate parameter");
        }
    }
    let p=|k:&str|params.get(k).map(String::as_str);
    match p("SERVICE"){
        None=>return missing("SERVICE"),
        Some(v) if !v.eq_ignore_ascii_case("WMTS")=>return invalid("SERVICE","Expected WMTS"),
        _=>{}
    }
    let Some(request)=p("REQUEST") else{return missing("REQUEST");};
    if request.eq_ignore_ascii_case("GetCapabilities"){
        if p("VERSION").is_some_and(|v|v!="1.0.0") || p("ACCEPTVERSIONS").is_some_and(|v|!v.split(',').any(|v|v=="1.0.0")){
            return exception("VersionNegotiationFailed","VERSION","Only WMTS 1.0.0 supported",StatusCode::BAD_REQUEST);
        }
        let mime = match p("ACCEPTFORMATS"){
            None=> "application/xml; charset=utf-8",
            Some(v)=>match v.split(',').find_map(|f|match f.trim(){
                "application/xml"=>Some("application/xml; charset=utf-8"),
                "text/xml"=>Some("text/xml; charset=utf-8"),
                _=>None
            }){
                Some(m)=>m,
                None=>return invalid("ACCEPTFORMATS","Only XML capabilities are supported")
            }
        };
        if p("UPDATESEQUENCE").is_some(){
            return invalid("UPDATESEQUENCE","Update sequence not supported");
        }
        if p("SECTIONS").is_some_and(|v|v!="All"){
            return invalid("SECTIONS","Only complete capabilities supported");
        }
        if params.keys().any(|k|!matches!(k.as_str(),"SERVICE"|"REQUEST"|"VERSION"|"ACCEPTVERSIONS"|"ACCEPTFORMATS"|"SECTIONS"|"UPDATESEQUENCE")){
            return invalid("REQUEST","Unsupported capabilities parameter");
        }
        return match discovery::origin(headers){
            Ok(o)=>capabilities(&s,&format!("{o}{prefix}/wmts"),mime),
            Err(_)=>invalid("SERVICE","Invalid service origin")
        };
    }
    if !request.eq_ignore_ascii_case("GetTile"){
        return exception("OperationNotSupported","REQUEST","Only GetCapabilities and GetTile are supported",StatusCode::BAD_REQUEST);
    }
    for k in ["VERSION","LAYER","STYLE","FORMAT","TILEMATRIXSET","TILEMATRIX","TILEROW","TILECOL"]{
        if p(k).is_none(){return missing(k);}
    }
    if params.keys().any(|k|!matches!(k.as_str(),"SERVICE"|"REQUEST"|"VERSION"|"LAYER"|"STYLE"|"FORMAT"|"TILEMATRIXSET"|"TILEMATRIX"|"TILEROW"|"TILECOL")){
        return invalid("REQUEST","Unsupported tile parameter");
    }
    for (key,value) in [("VERSION","1.0.0"),("STYLE","default"),("FORMAT","image/png"),("TILEMATRIXSET",MATRIX)]{
        if p(key)!=Some(value){return invalid(key,"Unsupported value");}
    }
    let Some((idx,l))=layer(&s,p("LAYER").unwrap())else{return invalid("LAYER","Unknown or unpublished layer");};
    let Some(z)=p("TILEMATRIX").unwrap().parse::<u8>().ok().filter(|z|p("TILEMATRIX")==Some(z.to_string().as_str())&&eligible(l,*z)) else{
        return invalid("TILEMATRIX","Unknown or unavailable tile matrix");
    };
    let Some(row)=p("TILEROW").and_then(|v|v.parse::<u32>().ok())else{return invalid("TILEROW","Invalid row");};
    let Some(col)=p("TILECOL").and_then(|v|v.parse::<u32>().ok())else{return invalid("TILECOL","Invalid column");};
    let Ok(t)=Tile::new(z,col,row)else{return exception("TileOutOfRange",if row>=1u32<<z{"TILEROW"}else{"TILECOL"},"Tile outside matrix limits",StatusCode::BAD_REQUEST);};
    match render(&s,idx,t).await {
        Ok(resp)=>resp,
        Err(e)=>exception("NoApplicableCode","REQUEST","Tile rendering failed; check server logs",e.0)
    }
}
async fn render(s:&Shared,idx:usize,t:Tile)->ApiResult<Response>{
    let gpu=s.use_gpu(None)?;
    let data=s.tile(idx,t,None,gpu).await?;
    Ok(image_response((*data).clone()))
}
fn links(href:String,rel:&str,mime:&str)->Value{json!({"href":href,"rel":rel,"type":mime})}
fn json_resp(v:Value)->Response{no_store(Json(v).into_response())}
fn ogc_error(status:StatusCode,desc:&str)->Response {
    no_store((status,Json(json!({"code":status.as_u16(),"description":desc}))).into_response())
}
fn limits(l:&Layer)->Vec<Value>{
    (0..=MAX_ZOOM).filter(|z|eligible(l,*z)).map(|z| {
        let max=(1u32<<z)-1;json!({"tileMatrix":z.to_string(),"minTileRow":0,"maxTileRow":max,"minTileCol":0,"maxTileCol":max})
    }).collect()
}
fn collection(l:&Layer,base:&str)->Value{
    let id=&l.cfg.id;let c=format!("{base}/collections/{id}");
    json!({"id":id,"title":l.cfg.title,"links":[links(c.clone(),"self","application/json"),links(format!("{c}/map/tiles"),"http://www.opengis.net/def/rel/ogc/1.0/tilesets-map","application/json")]})
}
fn tileset(l:&Layer,base:&str)->Value{
    let href=format!("{base}/collections/{}/map/tiles/{MATRIX}",l.cfg.id);
    json!({"title":l.cfg.title,"dataType":"map","crs":CRS,
        "tileMatrixSetURI":format!("http://www.opengis.net/def/tilematrixset/OGC/1.0/{MATRIX}"),
        "tileMatrixSetLimits":limits(l),
        "links":[links(href.clone(),"self","application/json"),
            links(format!("{base}/tileMatrixSets/{MATRIX}"),"http://www.opengis.net/def/rel/ogc/1.0/tiling-scheme","application/json"),
            json!({"href":format!("{href}/{{tileMatrix}}/{{tileRow}}/{{tileCol}}"),"rel":"item","type":"image/png","templated":true})]})
}
fn matrix_set()->Value{
    let matrices=(0..=MAX_ZOOM).map(|z|{
        let n=1u32<<z;json!({"id":z.to_string(),"scaleDenominator":scale_visibility::xyz(z),"cellSize":2.*ORIGIN/SIZE as f64/n as f64,
            "cornerOfOrigin":"topLeft","pointOfOrigin":[-ORIGIN,ORIGIN],"tileWidth":SIZE,"tileHeight":SIZE,"matrixWidth":n,"matrixHeight":n})
    }).collect::<Vec<_>>();
    json!({"id":MATRIX,"title":"Web Mercator quad","crs":CRS,"orderedAxes":["X","Y"],"boundingBox":{"lowerLeft":[-ORIGIN,-ORIGIN],"upperRight":[ORIGIN,ORIGIN],"crs":CRS},"tileMatrices":matrices})
}
pub(super) async fn ogc_landing(State(s):State<Shared>,headers:HeaderMap,RawQuery(q):RawQuery)->Response{ogc_at(s,"",&headers,"",q.as_deref()).await}
pub(super) async fn ogc_path(State(s):State<Shared>,AxPath(path):AxPath<String>,headers:HeaderMap,RawQuery(q):RawQuery)->Response{ogc_at(s,&path,&headers,"",q.as_deref()).await}
pub(super) async fn ogc_at(s:Shared,path:&str,headers:&HeaderMap,prefix:&str,q:Option<&str>)->Response{
    let is_tile=path.split('/').count()==8;
    if q.is_some_and(|v|!v.is_empty() && v!=if is_tile {"f=png"} else {"f=json"}) {
        return ogc_error(StatusCode::BAD_REQUEST,"Unsupported query parameter or format");
    }
    let Ok(origin)=discovery::origin(headers)else{return ogc_error(StatusCode::BAD_REQUEST,"Invalid service origin");};
    let base=format!("{origin}{prefix}/ogc");
    let not_found=||ogc_error(StatusCode::NOT_FOUND,"Unknown or unpublished resource");
    let segments=path.split('/').collect::<Vec<_>>();
    match segments.as_slice(){
        [""]=>json_resp(json!({"title":"Map Tile Studio – map tile discovery","description":"Read-only OGC API Tiles discovery subset; not certified","links":[links(base.clone(),"self","application/json"),links(format!("{base}/collections"),"data","application/json"),links(format!("{base}/tileMatrixSets"),"http://www.opengis.net/def/rel/ogc/1.0/tiling-schemes","application/json")]})),
        ["collections"]=>json_resp(json!({"collections":s.layers.iter().filter(|l|published(l)).map(|l|collection(l,&base)).collect::<Vec<_>>(),"links":[links(format!("{base}/collections"),"self","application/json")]})),
        ["tileMatrixSets"]=>json_resp(json!({"tileMatrixSets":[{"id":MATRIX,"title":"Web Mercator quad","links":[links(format!("{base}/tileMatrixSets/{MATRIX}"),"item","application/json")]}],"links":[links(format!("{base}/tileMatrixSets"),"self","application/json")]})),
        ["tileMatrixSets",MATRIX]=>json_resp(matrix_set()),
        ["collections",id]=>match layer(&s,id){Some((_,l))=>json_resp(collection(l,&base)),None=>not_found()},
        ["collections",id,"map","tiles"]=>match layer(&s,id){Some((_,l))=>json_resp(json!({"tilesets":[tileset(l,&base)],"links":[links(format!("{base}/collections/{id}/map/tiles"),"self","application/json")]})),None=>not_found()},
        ["collections",id,"map","tiles",MATRIX]=>match layer(&s,id){Some((_,l))=>json_resp(tileset(l,&base)),None=>not_found()},
        ["collections",id,"map","tiles",MATRIX,z,row,col]=>{
            let Some((idx,l))=layer(&s,id)else{return not_found();};
            let Some(z)=z.parse::<u8>().ok().filter(|v|v.to_string()==*z && eligible(l,*v))else{return not_found();};
            let (Ok(row),Ok(col))=(row.parse::<u32>(),col.parse::<u32>())else{return not_found();};
            let Ok(t)=Tile::new(z,col,row)else{return not_found();};
            match render(&s,idx,t).await {Ok(resp)=>resp,Err(e)=>ogc_error(e.0,"Tile rendering failed")}
        }
        _=>not_found()
    }
}
