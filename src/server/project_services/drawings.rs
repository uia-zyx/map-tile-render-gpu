//! Only managed project GeoPackages. The trusted helper operates on fixed
//! identifiers, bounded append-only versions and parameterized SQLite writes.
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{io::Write, path::Path, process::{Command, Stdio}};
#[derive(Debug)]
pub(crate) struct DrawingError(pub i32);
impl std::fmt::Display for DrawingError {
    fn fmt(&self, f:&mut std::fmt::Formatter<'_>)->std::fmt::Result { write!(f,"drawing operation failed ({})",self.0) }
}
impl std::error::Error for DrawingError {}
pub(crate) fn invoke(path:&Path,request:&Value)->Result<Value>{
    let data=serde_json::to_vec(request)?;
    ensure!(data.len()<=131072,"drawing request too large");
    let mut child=Command::new("/usr/bin/python3")
        .arg("-I").arg("-c").arg(include_str!("drawings.py")).arg(path)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().context("local drawing helper unavailable")?;
    let input=child.stdin.take().context("drawing helper input unavailable")?.write_all(&data);
    if input.is_err(){let _=child.kill();}
    let out=child.wait_with_output()?;
    input?;
    if !out.status.success(){return Err(DrawingError(out.status.code().unwrap_or(5)).into());}
    ensure!(out.stdout.len()<=2*1024*1024,"drawing snapshot exceeds size limit");
    Ok(serde_json::from_slice(&out.stdout)?)
}
