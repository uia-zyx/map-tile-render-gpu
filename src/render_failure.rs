//! Typed, intentionally bounded render failures. Unlike SourceFailure these
//! are never eligible for omission: paint/overlay work may already have run.
use std::fmt;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct RenderWorkLimit(pub &'static str,pub &'static str);
impl fmt::Display for RenderWorkLimit {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str(self.1)}
}
impl std::error::Error for RenderWorkLimit {}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct RenderStyleConflict(pub &'static str);
impl fmt::Display for RenderStyleConflict {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str(self.0)}
}
impl std::error::Error for RenderStyleConflict {}
