//! Bounded, purely typed feature-paint expressions. No executable expressions,
//! SQL or arbitrary field traversal are accepted. Rule predicates support a
//! small explicitly bounded Boolean tree; executable trees remain forbidden.
use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Number, Value};
use geojson::JsonObject;
use std::borrow::Cow;

const MAX_BRANCHES: usize = 16;
const MAX_CONDITIONS: usize = 8;
const MAX_ROWS: usize = 128;
const MAX_SCALAR_NUMBER: f64 = 1e12;
const MAX_PREDICATE_DEPTH: usize = 4;
const MAX_PREDICATE_NODES: usize = 32;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    Field { field: String },
    ParsedField { field: String, format: FieldFormat, #[serde(default, skip_serializing_if="Option::is_none")] json_path: Option<String> },
    Zoom,
}
/// Explicit, bounded coercion; never mutates the source record. A failed
/// conversion becomes JSON null, not zero or an empty string.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all="snake_case")]
pub enum FieldFormat { Number, String, Boolean }

pub(crate) fn validate_field_path(field:&str) -> Result<()> {
    ensure!(
        !field.trim().is_empty() && field.len() <= 128
            && field.split('.').count() <= 4
            && field.split('.').all(|part| !part.trim().is_empty()
                && part.len() <= 64
                && part.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '-' | ' '))),
        "invalid expression field path"
    );
    Ok(())
}
const MAX_JSON_TEXT:usize=4096;
const MAX_STRING_FIELD:usize=4096;
fn extract_json<'a>(value:&'a Value,path:&str)->Option<&'a Value>{
    crate::geometry::feature_property(value.as_object()?,path)
}
fn converted(value:&Value,format:FieldFormat)->Option<Value>{
    use FieldFormat::*;
    match format {
        Number=>match value {
            Value::Number(_) => Some(value.clone()),
            Value::String(s) if s.len()<=64 && !s.chars().any(char::is_control)=>{
                let s=s.trim();
                if let Ok(n)=s.parse::<i64>(){return Some(n.into());}
                if let Ok(n)=s.parse::<u64>(){return Some(n.into());}
                // An overflowing integral identifier must not silently round.
                let unsigned=s.trim_start_matches(['+','-']);
                if !unsigned.is_empty() && unsigned.bytes().all(|b|b.is_ascii_digit()){return None;}
                serde_json::Number::from_f64(s.parse::<f64>().ok()?).map(Value::Number)
            }
            _=>None,
        },
        String=>match value {
            Value::String(s) if s.len()<=MAX_STRING_FIELD && !s.chars().any(char::is_control)=>Some(Value::String(s.clone())),
            Value::Number(n)=>Some(Value::String(n.to_string())),
            Value::Bool(v)=>Some(Value::String(v.to_string())),
            _=>None,
        },
        Boolean=>match value {
            Value::Bool(v)=>Some(Value::Bool(*v)),
            Value::Number(n)=>match n.as_f64() {Some(0.)=>Some(Value::Bool(false)),Some(1.)=>Some(Value::Bool(true)),_=>None},
            Value::String(s) if s.len()<=16 && !s.chars().any(char::is_control)=>match s.trim().to_ascii_lowercase().as_str(){
                "true"|"yes"|"1"=>Some(Value::Bool(true)), "false"|"no"|"0"=>Some(Value::Bool(false)), _=>None
            },
            _=>None,
        },
    }
}
pub(crate) fn parse_field(props:&JsonObject,field:&str,format:FieldFormat,json_path:Option<&str>)->Value{
    let Some(value)=crate::geometry::feature_property(props,field) else{return Value::Null;};
    let result=if let Some(path)=json_path {
        match value {
            Value::String(s) if s.len()<=MAX_JSON_TEXT => serde_json::from_str::<Value>(s).ok().and_then(|v| extract_json(&v,path).and_then(|v|converted(v,format))),
            Value::Object(_)=>extract_json(value,path).and_then(|v|converted(v,format)),
            _=>None,
        }
    } else {converted(value,format)};
    result.unwrap_or(Value::Null)
}
enum InputValue<'a> {
    Missing,
    Property(Cow<'a, Value>),
    Zoom(u8),
}
impl Input {
    pub(crate) fn validate(&self) -> Result<()> {
        match self {
            Self::Field{field}=>validate_field_path(field)?,
            Self::ParsedField{field,json_path,..}=>{
                validate_field_path(field)?;
                if let Some(path)=json_path{validate_field_path(path)?;}
            },
            Self::Zoom=>(),
        }
        Ok(())
    }
    fn value<'a>(&self, props: &'a JsonObject, z: u8) -> InputValue<'a> {
        match self {
            Self::Zoom => InputValue::Zoom(z),
            Self::Field { field } => crate::geometry::feature_property(props, field)
                .map_or(InputValue::Missing, |v|InputValue::Property(Cow::Borrowed(v))),
            Self::ParsedField{field,format,json_path}=>InputValue::Property(Cow::Owned(parse_field(props,field,*format,json_path.as_deref()))),
        }
    }
}

fn scalar(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(_) => true,
        Value::String(s) => s.len() <= 128 && !s.chars().any(char::is_control),
        Value::Number(n) => n.as_f64().is_some_and(|v|v.is_finite() && v.abs()<=MAX_SCALAR_NUMBER),
        _ => false,
    }
}
fn numeric(value: &Value) -> Option<f64> {
    value.as_f64()
        .or_else(|| {
            let value = value.as_str()?;
            if value.len() > 64 || value.chars().any(char::is_control) {
                return None;
            }
            value.trim().parse::<f64>().ok()
        })
        .filter(|v| v.is_finite())
}
fn integer(n: &Number) -> Option<i128> {
    n.as_i64().map(i128::from).or_else(|| n.as_u64().map(i128::from))
}
fn number_eq(a: &Number, b: &Number) -> bool {
    // Preserve exact integer equality for large IDs; numerically equal
    // integer/float variants (e.g. 1 and 1.0) still have the same scalar type.
    match (integer(a), integer(b)) {
        (Some(a), Some(b)) => a == b,
        (Some(i), None) => b.as_f64().is_some_and(|v| v.is_finite() && v.fract() == 0. && v as i128 == i),
        (None, Some(i)) => a.as_f64().is_some_and(|v| v.is_finite() && v.fract() == 0. && v as i128 == i),
        (None, None) => a.as_f64() == b.as_f64(),
    }
}
fn scalar_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => number_eq(a, b),
        (Value::Null, Value::Null) => true,
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        _ => false,
    }
}
impl InputValue<'_> {
    fn is_null(&self) -> bool {
        match self { Self::Missing=>true,Self::Property(v)=>v.is_null(),Self::Zoom(_)=>false }
    }
    fn equals(&self, rhs: &Value) -> bool {
        match self {
            Self::Missing => false,
            Self::Property(lhs) => scalar_eq(lhs.as_ref(), rhs),
            Self::Zoom(z) => rhs.as_f64() == Some(f64::from(*z)),
        }
    }
    fn comparable(&self) -> bool {
        match self {Self::Missing=>false,Self::Property(v)=>!v.is_array()&&!v.is_object(),Self::Zoom(_)=>true}
    }
    fn number(&self) -> Option<f64> {
        match self {
            Self::Property(value) => numeric(value.as_ref()),
            Self::Zoom(z) => Some(f64::from(*z)),
            Self::Missing => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConditionOp { Eq, Ne, Lt, Lte, Gt, Gte, IsNull, IsNotNull }
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    input: Input,
    op: ConditionOp,
    // Preserve explicit JSON null rather than conflating it with a missing
    // field in the condition definition. is_null takes no value at all.
    #[serde(default, deserialize_with = "present_value", skip_serializing_if = "Option::is_none")]
    value: Option<Value>,
}
fn present_value<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}
impl Condition {
    // MVT projections contain only explicitly selected scalar attributes.
    pub(crate) fn native_source_input(&self)->&Input{&self.input}
    pub(crate) fn mvt_source_field(&self)->Option<(&str,bool)>{
        match &self.input{
            Input::Zoom=>None,
            Input::Field{field}=>Some((field,false)),
            Input::ParsedField{field,json_path,..}=>Some((field,json_path.is_some())),
        }
    }
    pub(crate) fn validate(&self) -> Result<()> {
        self.input.validate()?;
        match self.op {
            ConditionOp::IsNull | ConditionOp::IsNotNull => {
                ensure!(self.value.is_none(), "null tests do not take a value");
            }
            ConditionOp::Eq | ConditionOp::Ne => {
                ensure!(self.value.as_ref().is_some_and(scalar), "comparison requires a bounded scalar value");
            }
            _ => {
                ensure!(self.value.as_ref().is_some_and(|v| scalar(v) && numeric(v).is_some_and(|n|n.abs()<=MAX_SCALAR_NUMBER)),
                    "ordered comparison requires a finite numeric value");
            }
        }
        Ok(())
    }
    pub(crate) fn applies(&self, props: &JsonObject, z: u8) -> bool {
        let v = self.input.value(props, z);
        match self.op {
            ConditionOp::IsNull => v.is_null(),
            ConditionOp::IsNotNull => !v.is_null(),
            ConditionOp::Eq => self.value.as_ref().is_some_and(|q| v.equals(q)),
            ConditionOp::Ne => v.comparable() && self.value.as_ref().is_some_and(|q| !v.equals(q)),
            op => {
                let Some((a,b))=v.number().zip(self.value.as_ref().and_then(numeric)) else { return false; };
                match op {
                    ConditionOp::Lt => a < b,
                    ConditionOp::Lte => a <= b,
                    ConditionOp::Gt => a > b,
                    ConditionOp::Gte => a >= b,
                    _ => false,
                }
            }
        }
    }
}
/// A non-recursive and independently styled pass across the whole feature set.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PassMode { All, Any, None }

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolPass {
    pub title: String,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub mode: PassMode,
    pub conditions: Vec<Condition>,
    pub fill: [f32;4],
    pub stroke: [f32;4],
    pub width: f64,
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub dash: Option<[f64;2]>,
}
impl SymbolPass {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(!self.title.trim().is_empty() && self.title.len()<=128
            && !self.title.chars().any(char::is_control), "invalid symbol pass title");
        ensure!(self.min_zoom<=self.max_zoom && self.max_zoom<=22, "invalid symbol pass zoom range");
        ensure!(self.conditions.len()<=MAX_CONDITIONS &&
            (!self.conditions.is_empty() || matches!(self.mode,PassMode::All)),
            "symbol pass allows at most 8 conditions; empty conditions require all");
        for c in &self.conditions { c.validate()?; }
        ensure!(self.fill.into_iter().chain(self.stroke).all(|c|c.is_finite()&&(0. ..=1.).contains(&c))
            && self.width.is_finite()&&(0. ..=64.).contains(&self.width), "invalid symbol pass paint");
        ensure!(self.dash.is_none_or(|d|d.into_iter().all(|n|n.is_finite()&&(0.5..=256.).contains(&n))),
            "invalid symbol pass dash");
        Ok(())
    }
    pub(crate) fn matches(&self, props:&JsonObject,z:u8) -> bool {
        if z<self.min_zoom || z>self.max_zoom {return false;}
        match self.mode {
            PassMode::All=>self.conditions.iter().all(|c|c.applies(props,z)),
            PassMode::Any=>self.conditions.iter().any(|c|c.applies(props,z)),
            PassMode::None=>!self.conditions.iter().any(|c|c.applies(props,z)),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode { All, Any }
/// Native display filter, intentionally evaluated after source acquisition.
/// It never changes catalog/authorization predicates or SQL query cache keys.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureFilter { pub mode:Mode, pub conditions:Vec<Condition> }
impl FeatureFilter {
    pub fn validate(&self)->Result<()> {
        ensure!((1..=MAX_CONDITIONS).contains(&self.conditions.len()),"display filter requires 1..8 conditions");
        for condition in &self.conditions{condition.validate()?;}
        Ok(())
    }
    pub(crate) fn matches(&self,props:&JsonObject,z:u8)->bool {
        match self.mode {
            Mode::All=>self.conditions.iter().all(|c|c.applies(props,z)),
            Mode::Any=>self.conditions.iter().any(|c|c.applies(props,z)),
        }
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CaseBranch<T> {
    conditions: Vec<Condition>,
    mode: Mode,
    value: T,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MatchBranch<T> { key: Value, value: T }
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Stop<T> { at: f64, value: T }
/// A small, typed Boolean rule tree. It only uses the same comparisons and
/// missing-value semantics as the existing case expression. NOT negates the
/// child's Boolean result, including false comparisons on missing attributes.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RulePredicate {
    Condition { condition: Condition },
    All { children: Vec<RulePredicate> },
    Any { children: Vec<RulePredicate> },
    Not { child: Box<RulePredicate> },
}
impl RulePredicate {
    fn collect_native_inputs<'a>(&'a self,out:&mut Vec<&'a Input>){match self{
        Self::Condition{condition}=>out.push(condition.native_source_input()),
        Self::All{children}|Self::Any{children}=>for child in children{child.collect_native_inputs(out);},
        Self::Not{child}=>child.collect_native_inputs(out),
    }}
    fn validate(&self, depth:usize, count:&mut usize) -> Result<()> {
        *count+=1;
        ensure!(depth<=MAX_PREDICATE_DEPTH && *count<=MAX_PREDICATE_NODES,
            "rule predicate depth/node budget exceeded");
        match self {
            Self::Condition{condition}=>condition.validate()?,
            Self::All{children}|Self::Any{children}=>{
                ensure!((1..=MAX_CONDITIONS).contains(&children.len()),"rule group requires 1..8 children");
                for child in children {child.validate(depth+1,count)?;}
            }
            Self::Not{child}=>child.validate(depth+1,count)?,
        }
        Ok(())
    }
    fn matches(&self,props:&JsonObject,z:u8)->bool {
        match self {
            Self::Condition{condition}=>condition.applies(props,z),
            Self::All{children}=>children.iter().all(|c|c.matches(props,z)),
            Self::Any{children}=>children.iter().any(|c|c.matches(props,z)),
            Self::Not{child}=>!child.matches(props,z),
        }
    }
}
/// Rules evaluate in authored order. Continue replaces the current result but
/// permits a later matching rule to override it; stop returns immediately.
/// The ELSE value is used only when no rule matches. Zoom is the same native
/// render zoom used by every established style expression.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PaintRule<T> {
    min_zoom:u8,
    max_zoom:u8,
    predicate:RulePredicate,
    stop:bool,
    value:T,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Expression<T> {
    Literal { value: T },
    Case { branches: Vec<CaseBranch<T>>, fallback: T },
    Rules { rules: Vec<PaintRule<T>>, fallback: T },
    Match { input: Input, branches: Vec<MatchBranch<T>>, fallback: T },
    Step { input: Input, stops: Vec<Stop<T>>, fallback: T },
    Interpolate { input: Input, stops: Vec<Stop<T>>, fallback: T },
}
pub(crate) trait ExpressionValue: Copy {
    fn interpolate(a: Self,b: Self,t:f64) -> Self;
}
impl ExpressionValue for f64 {
    fn interpolate(a: Self,b: Self,t:f64) -> Self { a+(b-a)*t }
}
impl ExpressionValue for [f32;4] {
    fn interpolate(a: Self,b: Self,t:f64) -> Self {
        std::array::from_fn(|i| (f64::from(a[i])+(f64::from(b[i])-f64::from(a[i]))*t) as f32)
    }
}
impl<T:ExpressionValue> Expression<T> {
    fn collect_native_inputs<'a>(&'a self,out:&mut Vec<&'a Input>){match self{
        Self::Literal{..}=>{},
        Self::Case{branches,..}=>for branch in branches{for condition in &branch.conditions{out.push(condition.native_source_input());}},
        Self::Rules{rules,..}=>for rule in rules{rule.predicate.collect_native_inputs(out);},
        Self::Match{input,..}|Self::Step{input,..}|Self::Interpolate{input,..}=>out.push(input),
    }}
    fn validate(&self,valid:impl Fn(T)->bool) -> Result<usize> {
        let rows = match self {
            Self::Literal{value} => { ensure!(valid(*value),"expression value out of range"); 1 }
            Self::Case{branches,fallback} => {
                ensure!((1..=MAX_BRANCHES).contains(&branches.len()) && valid(*fallback),"invalid case branches or fallback");
                let mut count=branches.len();
                for b in branches {
                    ensure!((1..=MAX_CONDITIONS).contains(&b.conditions.len()) && valid(b.value),"invalid case conditions or value");
                    count+=b.conditions.len();
                    for c in &b.conditions { c.validate()?; }
                }
                count
            }
            Self::Rules{rules,fallback}=>{
                ensure!((1..=MAX_BRANCHES).contains(&rules.len()) && valid(*fallback),"invalid style rules or ELSE value");
                let mut count=rules.len();
                for rule in rules {
                    ensure!(rule.min_zoom<=rule.max_zoom && rule.max_zoom<=22 && valid(rule.value),
                        "invalid rule zoom range or paint value");
                    let mut nodes=0;
                    rule.predicate.validate(1,&mut nodes)?;
                    count+=nodes;
                }
                count
            }
            Self::Match{input,branches,fallback} => {
                input.validate()?;
                ensure!((1..=MAX_BRANCHES).contains(&branches.len()) && valid(*fallback),"invalid match branches or fallback");
                for (i,b) in branches.iter().enumerate() {
                    ensure!(scalar(&b.key) && valid(b.value),"invalid match key or value");
                    ensure!(!branches[..i].iter().any(|a| scalar_eq(&a.key,&b.key)),"duplicate expression match key");
                }
                branches.len()
            }
            Self::Step{input,stops,fallback}|Self::Interpolate{input,stops,fallback} => {
                input.validate()?;
                let minimum=if matches!(self,Self::Interpolate{..}){2}else{1};
                ensure!((minimum..=MAX_BRANCHES).contains(&stops.len()) && valid(*fallback),"invalid expression stops or fallback");
                for (i,s) in stops.iter().enumerate(){
                    ensure!(s.at.is_finite() && s.at.abs()<=MAX_SCALAR_NUMBER && valid(s.value) && (i==0 || stops[i-1].at<s.at),
                        "expression stops must be strictly increasing and finite");
                }
                stops.len()
            }
        };
        Ok(rows)
    }
    pub(crate) fn evaluate(&self,props:&JsonObject,z:u8) -> T {
        match self {
            Self::Literal{value} => *value,
            Self::Case{branches,fallback} => branches.iter().find(|b| match b.mode {
                Mode::All => b.conditions.iter().all(|c|c.applies(props,z)),
                Mode::Any => b.conditions.iter().any(|c|c.applies(props,z)),
            }).map_or(*fallback,|b|b.value),
            Self::Rules{rules,fallback}=>{
                let mut result=*fallback;
                for rule in rules {
                    if (rule.min_zoom..=rule.max_zoom).contains(&z) && rule.predicate.matches(props,z) {
                        result=rule.value;
                        if rule.stop {break;}
                    }
                }
                result
            }
            Self::Match{input,branches,fallback} => {
                let v=input.value(props,z);
                branches.iter().find(|b|v.equals(&b.key)).map_or(*fallback,|b|b.value)
            }
            Self::Step{input,stops,fallback} => {
                let Some(v)=input.value(props,z).number() else {return *fallback;};
                let index=stops.partition_point(|stop|stop.at<=v);
                index.checked_sub(1).map_or(*fallback,|i|stops[i].value)
            }
            Self::Interpolate{input,stops,fallback} => {
                let Some(v)=input.value(props,z).number() else {return *fallback;};
                let Some(first)=stops.first() else {return *fallback;};
                let idx=stops.partition_point(|s|s.at<=v);
                if idx==0 {return first.value;}
                if idx==stops.len(){return stops[idx-1].value;}
                let (a,b)=(&stops[idx-1],&stops[idx]);
                let d=b.at-a.at;
                let t=if d.is_finite() {(v-a.at)/d}else{
                    let scale=a.at.abs().max(b.at.abs());
                    (v/scale-a.at/scale)/(b.at/scale-a.at/scale)
                };
                T::interpolate(a.value,b.value,t.clamp(0.,1.))
            }
        }
    }
    pub(crate) fn max_output(&self, f:impl Fn(T)->f64) -> f64 {
        match self {
            Self::Literal{value} => f(*value),
            Self::Case{branches,fallback} => branches.iter().map(|b|f(b.value)).fold(f(*fallback),f64::max),
            Self::Rules{rules,fallback} => rules.iter().map(|r|f(r.value)).fold(f(*fallback),f64::max),
            Self::Match{branches,fallback,..} => branches.iter().map(|b|f(b.value)).fold(f(*fallback),f64::max),
            Self::Step{stops,fallback,..}|Self::Interpolate{stops,fallback,..} =>
                stops.iter().map(|s|f(s.value)).fold(f(*fallback),f64::max),
        }
    }
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StyleExpressions {
    #[serde(skip_serializing_if="Option::is_none")]
    pub fill:Option<Expression<[f32;4]>>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub stroke:Option<Expression<[f32;4]>>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub point:Option<Expression<[f32;4]>>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub width:Option<Expression<f64>>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub radius:Option<Expression<f64>>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub opacity:Option<Expression<f64>>,
}
impl StyleExpressions {
    pub(crate) fn native_source_inputs(&self)->Vec<&Input>{
        let mut out=Vec::new();
        for expr in [&self.fill,&self.stroke,&self.point].into_iter().flatten(){expr.collect_native_inputs(&mut out);}
        for expr in [&self.width,&self.radius,&self.opacity].into_iter().flatten(){expr.collect_native_inputs(&mut out);}
        out
    }
    pub fn is_empty(&self)->bool {
        self.fill.is_none() && self.stroke.is_none() && self.point.is_none()
        && self.width.is_none() && self.radius.is_none() && self.opacity.is_none()
    }
    pub(crate) fn affects_surfaces(&self)->bool {
        self.fill.is_some() || self.stroke.is_some() || self.width.is_some() || self.opacity.is_some()
    }
    pub fn validate(&self)->Result<()> {
        ensure!(!self.is_empty(),"empty style expression set");
        let rgba=|v:[f32;4]|v.iter().all(|x|(0.0..=1.0).contains(x));
        let size=|v:f64|(0.0..=64.0).contains(&v);
        let mut rows=0;
        for expr in [&self.fill,&self.stroke,&self.point].into_iter().flatten(){rows+=expr.validate(rgba)?;}
        for expr in [&self.width,&self.radius].into_iter().flatten(){rows+=expr.validate(size)?;}
        if let Some(expr)=&self.opacity { rows+=expr.validate(|v|(0.0..=1.0).contains(&v))?; }
        if rows>MAX_ROWS { bail!("style expression row budget exceeded"); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn expr(value:Value)->Expression<f64>{serde_json::from_value(value).unwrap()}
    #[test]
    fn parsed_attributes_are_explicit_bounded_and_non_mutating(){
        let props=json!({"literal.n":" 20 ", "literal":{"n":"5"}, "enabled":"YES",
            "payload":"{\"detail\":{\"height\":\"12.5\"},\"detail.height\":\"18\"}",
            "object":{"flag":"no"}, "bad":"not a number", "arr":[1], "null":null,
            "large":"18446744073709551615", "overflow":"1e999"}).as_object().unwrap().clone();
        let original=props.clone();
        assert_eq!(parse_field(&props,"literal.n",FieldFormat::Number,None),json!(20));
        assert_eq!(parse_field(&props,"enabled",FieldFormat::Boolean,None),json!(true));
        assert_eq!(parse_field(&props,"payload",FieldFormat::Number,Some("detail.height")),json!(18));
        assert_eq!(parse_field(&props,"object",FieldFormat::Boolean,Some("flag")),json!(false));
        assert_eq!(parse_field(&props,"large",FieldFormat::Number,None),json!(u64::MAX));
        for key in ["missing","null","bad","arr","overflow"]{
            assert_eq!(parse_field(&props,key,FieldFormat::Number,None),Value::Null);
        }
        assert_eq!(parse_field(&props,"payload",FieldFormat::Number,Some("invalid")),Value::Null);
        assert_eq!(props,original);
        let parsed=expr(json!({"op":"match","input":{"kind":"parsed_field","field":"literal.n","format":"number"},"branches":[{"key":20,"value":7}],"fallback":1}));
        assert!(parsed.validate(|_|true).is_ok());
        assert_eq!(parsed.evaluate(&props,0),7.);
        let invalid=expr(json!({"op":"match","input":{"kind":"parsed_field","field":"literal.n","format":"number","json_path":"a..b"},"branches":[{"key":20,"value":7}],"fallback":1}));
        assert!(invalid.validate(|_|true).is_err());
        let filter:FeatureFilter=serde_json::from_value(json!({"mode":"all","conditions":[{"input":{"kind":"parsed_field","field":"enabled","format":"boolean"},"op":"eq","value":true}]})).unwrap();
        assert!(filter.validate().is_ok()&&filter.matches(&props,0)&&!filter.matches(&JsonObject::new(),0));
    }
    #[test]
    fn typed_match_missing_and_numeric_stops() {
        let m=expr(json!({"op":"match","input":{"kind":"field","field":"tag.kind"},"branches":[
            {"key":null,"value":1},{"key":1,"value":2},{"key":"1","value":3}],"fallback":4}));
        assert_eq!(m.validate(|_|true).unwrap(),3);
        let p=|v:Value|json!({"tag":{"kind":v}}).as_object().unwrap().clone();
        assert_eq!(m.evaluate(&JsonObject::new(),0),4.);
        assert_eq!(m.evaluate(&p(Value::Null),0),1.);
        assert_eq!(m.evaluate(&p(json!(1.0)),0),2.);
        assert_eq!(m.evaluate(&p(json!("1")),0),3.);
        let exact=json!({"tag.kind":"1","tag":{"kind":1}}).as_object().unwrap().clone();
        assert_eq!(m.evaluate(&exact,0),3.);
        let s=expr(json!({"op":"step","input":{"kind":"zoom"},"stops":[{"at":5,"value":2},{"at":9,"value":7}],"fallback":1}));
        assert_eq!(s.evaluate(&exact,4),1.);assert_eq!(s.evaluate(&exact,5),2.);assert_eq!(s.evaluate(&exact,9),7.);
        let i=expr(json!({"op":"interpolate","input":{"kind":"field","field":"price"},"stops":[{"at":0,"value":4},{"at":10,"value":14}],"fallback":2}));
        assert_eq!(i.evaluate(&json!({"price":"5"}).as_object().unwrap().clone(),0),9.);
        assert_eq!(i.evaluate(&json!({"price":-1}).as_object().unwrap().clone(),0),4.);
        assert_eq!(i.evaluate(&JsonObject::new(),0),2.);
    }
    #[test]
    fn rule_tree_order_else_zoom_and_limits(){
        let c=|field:&str,value:Value|json!({"kind":"condition","condition":{"input":{"kind":"field","field":field},"op":"eq","value":value}});
        let p=json!({"kind":"all","children":[c("a",json!(1)),{"kind":"any","children":[c("b",json!(true)),{"kind":"not","child":c("c",json!("blocked"))}]}]});
        let make=|stop:bool| expr(json!({"op":"rules","rules":[
            {"min_zoom":2,"max_zoom":4,"predicate":p,"stop":stop,"value":5},
            {"min_zoom":3,"max_zoom":8,"predicate":c("a",json!(1)),"stop":true,"value":9}
        ],"fallback":1}));
        let props=json!({"a":1,"b":false,"c":"open"}).as_object().unwrap().clone();
        let e=make(false);
        assert!(e.validate(|v|(0. ..=10.).contains(&v)).is_ok());
        assert_eq!(e.evaluate(&props,1),1.);
        assert_eq!(e.evaluate(&props,2),5.);
        assert_eq!(e.evaluate(&props,3),9.);
        assert_eq!(make(true).evaluate(&props,4),5.);
        assert_eq!(make(true).evaluate(&props,5),9.);
        assert_eq!(e.evaluate(&JsonObject::new(),3),1.);
        assert_eq!(e.max_output(|v|v),9.);
        let invalid=|predicate:Value,min_zoom:u8,max_zoom:u8|expr(json!({"op":"rules","rules":[
            {"min_zoom":min_zoom,"max_zoom":max_zoom,"predicate":predicate,"stop":true,"value":4}
        ],"fallback":0}));
        assert!(invalid(json!({"kind":"all","children":[]}),0,22).validate(|_|true).is_err());
        assert!(invalid(c("a",json!(1)),9,8).validate(|_|true).is_err());
        assert!(invalid(c("a",json!(1)),0,23).validate(|_|true).is_err());
        let mut deep=c("a",json!(1));
        for _ in 0..4 {deep=json!({"kind":"not","child":deep});}
        assert!(invalid(deep,0,22).validate(|_|true).is_err());
        let branch=json!({"kind":"all","children":vec![c("a",json!(1));8]});
        assert!(invalid(json!({"kind":"any","children":vec![branch;4]}),0,22).validate(|_|true).is_err());
    }
    #[test]
    fn case_null_and_rejection() {
        let c=expr(json!({"op":"case","branches":[
            {"conditions":[{"input":{"kind":"field","field":"n"},"op":"ne","value":0}],"mode":"all","value":3},
            {"conditions":[{"input":{"kind":"field","field":"n"},"op":"is_null"}],"mode":"any","value":2}
        ],"fallback":1}));
        assert!(c.validate(|v|(0. ..=10.).contains(&v)).is_ok());
        assert_eq!(c.evaluate(&JsonObject::new(),0),2.);
        assert_eq!(c.evaluate(&json!({"n":1}).as_object().unwrap().clone(),0),3.);
        assert_eq!(c.evaluate(&json!({"n":0}).as_object().unwrap().clone(),0),1.);
        let explicit=expr(json!({"op":"case","branches":[{"conditions":[{"input":{"kind":"field","field":"n"},"op":"eq","value":null}],"mode":"all","value":8}],"fallback":1}));
        assert!(explicit.validate(|_|true).is_ok());
        assert_eq!(explicit.evaluate(&json!({"n":null}).as_object().unwrap().clone(),0),8.);
        assert_eq!(explicit.evaluate(&JsonObject::new(),0),1.);
        for bad in [
            json!({"op":"case","branches":[{"conditions":[{"input":{"kind":"zoom"},"op":"eq"}],"mode":"all","value":1}],"fallback":0}),
            json!({"op":"match","input":{"kind":"field","field":"a..b"},"branches":[{"key":1,"value":1}],"fallback":0}),
            json!({"op":"match","input":{"kind":"zoom"},"branches":[{"key":1,"value":1},{"key":1.0,"value":2}],"fallback":0}),
            json!({"op":"step","input":{"kind":"zoom"},"stops":[{"at":2,"value":1},{"at":1,"value":2}],"fallback":0})
        ]{ assert!(expr(bad).validate(|_|true).is_err()); }
        let wrong:StyleExpressions=serde_json::from_value(json!({"radius":{"op":"literal","value":65}})).unwrap();
        assert!(wrong.validate().is_err());
        assert!(serde_json::from_value::<StyleExpressions>(json!({"fill":{"op":"eval","value":"code"}})).is_err());
    }
}
