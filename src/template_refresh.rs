//! Explicit, revision-checked refresh of an existing configured project's paint.
//! Source aliases, geometry, filters, order, drawings and shared styles never
//! enter the selectable property list. The client cannot supply style values.
use super::*;
use std::collections::{BTreeMap,HashSet};

const MAX_CHANGES:usize=2048;
const STYLE_FIELDS:&[&str]=&[
    "fill","polygon_fills","expressions","symbol_passes","feature_fill","point_outline",
    "stroke","width","point","radius","generalize","generalization","road_attributes",
    "line_options","road_options","point_declutter","building_aggregation","label","dash",
    "casing","symbol","hatch","pattern","point_asset","civil_symbols",
    "civil_symbols_monochrome","civil_symbols_fallback","civil_symbols_historical",
];
const NODE_FIELDS:&[&str]=&["opacity","blend_mode","hillshade","raster_display"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PreviewRequest {preset:builtin::Preset,expected_revision:String}
#[derive(Clone,Debug,Deserialize,Serialize,Hash,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
struct Selection {layer_id:String,property:String}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ApplyRequest{preset:builtin::Preset,expected_revision:String,selected:Vec<Selection>}
#[derive(Clone,Serialize)]
struct Change{property:String,before:Value,after:Value}
#[derive(Serialize)]
struct LayerPreview{id:String,title:String,changes:Vec<Change>}
#[derive(Serialize)]
struct Preview{revision:String,layers:Vec<LayerPreview>,skipped:usize,missing:usize}

fn configured<'a>(draft:&'a ProjectDraft,alias:&str)->Option<&'a str>{
    draft.sources.iter().find_map(|s|match s{ProjectSource::Configured{id,layer_id} if id==alias=>Some(layer_id.as_str()),_=>None})
}
fn leaves<'a>(nodes:&'a [ProjectNode],out:&mut BTreeMap<&'a str,&'a ProjectNode>){
    for node in nodes{match node{
        ProjectNode::Group{children,..}=>leaves(children,out),
        ProjectNode::Layer{id,..}=>{out.insert(id,node);}
    }}
}
fn diff(current:&ProjectDraft,template:&ProjectDraft,revision:String)->Result<Preview>{
    let mut existing=BTreeMap::new();let mut stock=BTreeMap::new();leaves(&current.nodes,&mut existing);leaves(&template.nodes,&mut stock);
    let mut layers=Vec::new();let mut skipped=0;let mut total=0;
    for (id,node) in &existing{
        let ProjectNode::Layer{title,source_id,style_ref,..}=node else{continue};
        let Some(next)=stock.get(id) else{skipped+=1;continue};
        let ProjectNode::Layer{source_id:other,style_ref:other_ref,..}=next else{continue};
        let same=configured(current,source_id).zip(configured(template,other)).is_some_and(|(a,b)|a==b);
        if !same||style_ref.is_some()||other_ref.is_some(){skipped+=1;continue}
        let a=serde_json::to_value(node)?;let b=serde_json::to_value(next)?;
        let mut changes=Vec::new();
        for field in STYLE_FIELDS{if a["style"][*field]!=b["style"][*field]{
            changes.push(Change{property:format!("style.{field}"),before:a["style"][*field].clone(),after:b["style"][*field].clone()});
        }}
        for field in NODE_FIELDS{if a[*field]!=b[*field]{changes.push(Change{property:(*field).into(),before:a[*field].clone(),after:b[*field].clone()});}}
        if !changes.is_empty(){total+=changes.len();layers.push(LayerPreview{id:(*id).into(),title:title.clone(),changes});}
    }
    anyhow::ensure!(total<=MAX_CHANGES,"too many template properties");
    let missing=stock.keys().filter(|id|!existing.contains_key(*id)).count();
    Ok(Preview{revision,layers,skipped,missing})
}
fn patch(draft:&mut ProjectDraft,preview:&Preview,selected:&[Selection])->Result<bool>{
    anyhow::ensure!(!selected.is_empty()&&selected.len()<=MAX_CHANGES,"select template properties");
    let wanted:HashSet<_>=selected.iter().cloned().collect();anyhow::ensure!(wanted.len()==selected.len(),"duplicate selection");
    let mut by_layer:BTreeMap<&str,Vec<&Change>>=BTreeMap::new();let mut matched=0;let mut assets=false;
    for layer in &preview.layers{for change in &layer.changes{
        if wanted.contains(&Selection{layer_id:layer.id.clone(),property:change.property.clone()}){
            by_layer.entry(&layer.id).or_default().push(change);matched+=1;
            assets|=matches!(change.property.as_str(),"style.pattern"|"style.point_asset"|"style.civil_symbols"|"style.civil_symbols_historical")&&!change.after.is_null()&&change.after!=Value::Bool(false);
        }
    }}
    anyhow::ensure!(matched==wanted.len(),"unknown or unchanged template property");
    fn visit(nodes:&mut [ProjectNode],changes:&BTreeMap<&str,Vec<&Change>>)->Result<()>{
        for node in nodes{match node{
            ProjectNode::Group{children,..}=>visit(children,changes)?,
            ProjectNode::Layer{id,style_ref,..}=>{
                let Some(props)=changes.get(id.as_str()) else{continue};
                anyhow::ensure!(style_ref.is_none(),"shared style cannot be refreshed");
                let mut next=serde_json::to_value(&*node)?;
                for change in props{
                    let (object,key)=if let Some(field)=change.property.strip_prefix("style."){
                        anyhow::ensure!(STYLE_FIELDS.contains(&field),"invalid paint field");
                        (next["style"].as_object_mut().context("missing style")?,field)
                    }else{
                        anyhow::ensure!(NODE_FIELDS.contains(&change.property.as_str()),"invalid layer paint field");
                        (next.as_object_mut().context("missing layer")?,change.property.as_str())
                    };
                    if change.after.is_null(){object.remove(key);}else{object.insert(key.into(),change.after.clone());}
                }
                *node=serde_json::from_value(next)?;
            }
        }}
        Ok(())
    }
    visit(&mut draft.nodes,&by_layer)?;draft.validate()?;Ok(assets)
}
fn prepare(base:&Shared,store:&ProjectStore,k:&str,preset:builtin::Preset,expected:&str)->ApiResult<(ProjectDraft,Preview)>{
    if !valid_revision(expected){return Err(bad("valid project revision required"));}
    let (draft,revision)=store.read_active_revision(k).map_err(fail)?.ok_or_else(unknown)?;
    if revision.as_deref()!=Some(expected){return Err(revision_conflict());}
    let mut template=builtin::project_draft(preset,base,"Template".into()).map_err(|_|bad("template is unavailable for configured sources"))?;
    builtin::apply_draft(preset,&mut template,base).map_err(|_|bad("template is unavailable for configured sources"))?;
    let preview=diff(&draft,&template,expected.into()).map_err(|_|bad("template preview exceeds project limits"))?;
    Ok((draft,preview))
}
pub(super) async fn preview(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<PreviewRequest>)->ApiResult<Response>{
    slug(&k)?;history_guard()?;if !s.store.enabled(){return Err(unavailable())}
    let result=tokio::task::spawn_blocking(move||prepare(&s.base,&s.store,&k,r.preset,&r.expected_revision)).await.map_err(|e|fail(e.into()))??;
    Ok(no_store(Json(result.1).into_response()))
}
pub(super) async fn apply(State(s):State<Service>,AxPath(k):AxPath<String>,Json(r):Json<ApplyRequest>)->ApiResult<Response>{
    slug(&k)?;history_guard()?;if !s.store.enabled(){return Err(unavailable())}
    let srv=s.clone();let key=k.clone();let expected=r.expected_revision.clone();
    let (draft,assets)=tokio::task::spawn_blocking(move||->ApiResult<(ProjectDraft,bool)>{
        let (mut draft,preview)=prepare(&srv.base,&srv.store,&key,r.preset,&r.expected_revision)?;
        let assets=patch(&mut draft,&preview,&r.selected).map_err(|_|bad("selected template properties are invalid or incompatible; select related paint properties together"))?;
        Ok((draft,assets))
    }).await.map_err(|e|fail(e.into()))??;
    let result=s.activate_checked(&k,draft,false,None,Some(expected),None,assets).await?;
    Ok(no_store(Json(result).into_response()))
}

#[cfg(test)]
mod tests{
    use super::*;
    fn draft()->ProjectDraft{serde_json::from_value(json!({"title":"Existing","sources":[{"kind":"configured","id":"a","layer_id":"a"},{"kind":"configured","id":"b","layer_id":"b"}],"nodes":[
        {"kind":"group","id":"group","title":"Existing group","children":[{"kind":"layer","id":"a","title":"Custom title","source_id":"a","style":{"fill":[0,1,0,1],"stroke":[1,0,0,1],"width":4},"visible":false,"opacity":0.4,"min_zoom":5,"max_zoom":19,"filter":{"op":"eq","column":"category","value":"x"}}]},
        {"kind":"layer","id":"b","title":"Other","source_id":"b","style":{"fill":[0,0,1,1]},"visible":true,"opacity":1,"min_zoom":0,"max_zoom":22}
    ]})).unwrap()}
    #[test]fn selected_property_only_and_source_identity(){
        let mut current=draft();let mut target=current.clone();
        let ProjectNode::Group{children,..}=&mut target.nodes[0]else{panic!()};let ProjectNode::Layer{style,opacity,visible,..}=&mut children[0]else{panic!()};
        style.fill=[1.,1.,0.,1.];style.stroke=[0.,0.,0.,1.];*opacity=1.;*visible=true;
        let ProjectNode::Layer{style,source_id,..}=&mut target.nodes[1]else{panic!()};style.fill=[1.,0.,0.,1.];*source_id="a".into();
        let preview=diff(&current,&target,"r".into()).unwrap();assert_eq!(preview.layers.len(),1);assert_eq!(preview.skipped,1);assert_eq!(preview.layers[0].changes.len(),3);
        let before=serde_json::to_value(&current).unwrap();
        let select=Selection{layer_id:"a".into(),property:"style.fill".into()};assert!(!patch(&mut current,&preview,&[select]).unwrap());
        let mut expected=before;expected["nodes"][0]["children"][0]["style"]["fill"]=json!([1.,1.,0.,1.]);assert_eq!(serde_json::to_value(&current).unwrap(),expected);
        assert!(patch(&mut current,&preview,&[Selection{layer_id:"a".into(),property:"source_id".into()}]).is_err());
    }
}
