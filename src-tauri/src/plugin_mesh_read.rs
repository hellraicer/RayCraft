//! Protocol 3 model-space mesh encoding. No IPC or renderer dependencies.
use dragonfruit_plugin_sdk::read::{codes,limits,MeshReadRequest};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::collections::HashMap;
const MIB:u64=1<<20;
pub const SMALL:&str="maxChunkBytes too small for this mesh; use at least 1048576";
pub type Error=(&'static str,&'static str);
const INVALID:Error=(codes::INVALID_REQUEST,SMALL);
const LARGE:Error=(codes::MESH_TOO_LARGE,"mesh exceeds 2 GiB");
pub struct Output {pub header:Vec<u8>,pub bulk:Vec<u8>,pub chunk:usize}

pub fn chunk_size(r:&MeshReadRequest)->Result<u64,Error>{
 if r.space.as_deref().unwrap_or("model")!="model"{return Err((codes::INVALID_REQUEST,"only model space is supported"))}
 match r.max_chunk_bytes.unwrap_or(MIB){
 n @ 64..=limits::MAX_CHUNK_BYTES=>Ok(n),
 _=>Err((codes::INVALID_REQUEST,"maxChunkBytes must be 64..67108863"))
 }
}
fn checked(v:&Value)->Result<Vec<u8>,Error>{
 let b=serde_json::to_vec(v).map_err(|_|(codes::INTERNAL,"header serialization failed"))?;
 if b.len()>limits::MAX_RESULT_HEADER_BYTES{return Err(INVALID)}
 Ok(b)
}
// With zero positions this is a lower bound. Adding vertices can only
// increase numeric widths, chunk count and the last chunk's byte length.
// The SDK builds the header, so the test host sends the same fields (no `transform`).
fn header(r:&MeshReadRequest,rev:u64,tri:u64,pos:u64,chunk:u64)->Result<Value,Error>{
 dragonfruit_plugin_sdk::read::mesh_read_header(r,rev,tri,pos,chunk)
}
pub fn preflight(r:&MeshReadRequest,rev:u64,tri:u64)->Result<(),Error>{
 header(r,rev,tri,0,chunk_size(r)?)?; Ok(())
}
pub fn encode(r:&MeshReadRequest,rev:u64,tri:u64,soup:Vec<u8>,mut poll:impl FnMut()->Result<(),Error>)->Result<Output,Error>{
 let chunk=chunk_size(r)?;
 if soup.len()%36!=0 || soup.len() as u64/36!=tri{return Err((codes::INTERNAL,"triangle count mismatch"))}
 let mut vertices=HashMap::<[u8;12],u32>::new();
 let mut bulk=Vec::new();
 let mut indices=Vec::with_capacity(soup.len()/3);
 for (i,p) in soup.chunks_exact(12).enumerate(){
 if i%16384==0{poll()?}
 let key:[u8;12]=p.try_into().unwrap();
 let id=match vertices.entry(key){
 std::collections::hash_map::Entry::Occupied(e)=>*e.get(),
 std::collections::hash_map::Entry::Vacant(e)=>{
 if bulk.len() as u64+12+tri*12>limits::MAX_MESH_BYTES{return Err(LARGE)}
 if p.chunks_exact(4).any(|x|!f32::from_le_bytes(x.try_into().unwrap()).is_finite()){return Err((codes::INTERNAL,"non-finite coordinate"))}
 let id=(bulk.len()/12) as u32;
 bulk.extend_from_slice(p);e.insert(id);id
 }};
 indices.extend_from_slice(&id.to_le_bytes());
 }
 drop(soup);drop(vertices);
 let mut h=header(r,rev,tri,bulk.len() as u64,chunk)?;
 bulk.append(&mut indices);drop(indices);
 let mut all=Sha256::new();
 for (i,b) in bulk.chunks(chunk as usize).enumerate(){
 let mut part=Sha256::new();
 for piece in b.chunks(MIB as usize){poll()?;part.update(piece);all.update(piece)}
 h["chunks"][i]["sha256"]=json!(format!("{:x}",part.finalize()));
 }
 h["bulkSha256"]=json!(format!("{:x}",all.finalize()));
 Ok(Output{header:checked(&h)?,bulk,chunk:chunk as usize})
}

#[cfg(test)]
mod tests{
use super::*;
use dragonfruit_plugin_sdk::read::{check_mesh_header,MeshReadResult};
fn request()->MeshReadRequest{MeshReadRequest::new(1,"cube",1,Some(64))}
#[test]
fn tiny_exact_and_chunked(){
 let mut soup=vec![0u8;72];
 soup[12..16].copy_from_slice(&1f32.to_le_bytes());
 soup[24..28].copy_from_slice(&(1f32.to_bits()+1).to_le_bytes());
 soup[36..40].copy_from_slice(&(-0f32).to_le_bytes());
 let out=encode(&request(),1,2,soup,||Ok(())).unwrap();
 let h:MeshReadResult=serde_json::from_slice(&out.header).unwrap();
 check_mesh_header(&h).unwrap();
 assert_eq!((h.vertex_count,h.chunk_count),(4,2));
 assert_eq!(h.bulk_sha256,format!("{:x}",Sha256::digest(&out.bulk)));
 for (c,b) in h.chunks.iter().zip(out.bulk.chunks(out.chunk)){
 assert_eq!(c.sha256,format!("{:x}",Sha256::digest(b)));
 }
}
#[test]
fn retry_larger(){
 let mut r=request();
 // 2 MiB rounded up to the nearest complete 12-byte vector.
 let n=(2*MIB).div_ceil(12)-1;
 assert_eq!(preflight(&r,1,n),Err(INVALID));
 r.max_chunk_bytes=Some(MIB);
 preflight(&r,1,n).unwrap();
 let out=encode(&r,1,n,vec![0;n as usize*36],||Ok(())).unwrap();
 assert_eq!(out.bulk.len(),2097156);
 assert_eq!(out.bulk.chunks(out.chunk).count(),3);
}
#[test]
fn utf8_boundary(){
 let mut r=request();
 let n=limits::MAX_RESULT_HEADER_BYTES;
 let len=checked(&header(&r,1,1,36,64).unwrap()).unwrap().len();
 r.model_id.push_str(&"x".repeat(n-len-1));
 assert_eq!(checked(&header(&r,1,1,36,64).unwrap()).unwrap().len(),n-1);
 r.model_id.push('x');
 assert_eq!(checked(&header(&r,1,1,36,64).unwrap()).unwrap().len(),n);
 r.model_id.push('x');
 assert_eq!(header(&r,1,1,36,64),Err(INVALID));
}
/// The SDK's test data must be what this host sends: same fields, same
/// values. Guards the test host (it plays these files) against drifting from
/// the real header, e.g. a `transform` RayCraft does not send.
#[test]
fn header_equals_the_sdk_test_data(){
 let dir=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../rust/dragonfruit-plugin-sdk/examples/read_data");
 for n in 1..=4{
 let mut want:Value=serde_json::from_slice(&std::fs::read(dir.join(format!("mesh_read_response_{n}.json"))).unwrap()).unwrap();
 let mut bulk=Vec::new();
 for c in want["chunks"].as_array_mut().unwrap(){
 bulk.extend(std::fs::read(dir.join(c["bulkFile"].as_str().unwrap())).unwrap());
 c.as_object_mut().unwrap().remove("bulkFile");
 }
 // The triangle soup the renderer would hand over.
 let pos=want["positions"]["byteLength"].as_u64().unwrap() as usize;
 let soup:Vec<u8>=bulk[pos..].chunks_exact(4).flat_map(|i|{let o=u32::from_le_bytes(i.try_into().unwrap()) as usize*12;bulk[o..o+12].to_vec()}).collect();
 let r=MeshReadRequest::new(want["id"].as_u64().unwrap(),want["modelId"].as_str().unwrap(),
 want["sceneRevision"].as_u64().unwrap(),Some(want["chunks"][0]["byteLength"].as_u64().unwrap()));
 let tri=want["triangleCount"].as_u64().unwrap();
 let out=encode(&r,want["geometryRevision"].as_u64().unwrap(),tri,soup.clone(),||Ok(())).unwrap();
 let mut got:Value=serde_json::from_slice(&out.header).unwrap();
 // The host welds in first-use order, the data file in its own: only the hashes differ.
 for (i,c) in want["chunks"].as_array().unwrap().iter().enumerate(){got["chunks"][i]["sha256"]=c["sha256"].clone();}
 got["bulkSha256"]=want["bulkSha256"].clone();
 assert_eq!(got,want,"mesh_read_response_{n}.json differs from the host's header");
 let again:Vec<u8>=out.bulk[pos..].chunks_exact(4).flat_map(|i|{let o=u32::from_le_bytes(i.try_into().unwrap()) as usize*12;out.bulk[o..o+12].to_vec()}).collect();
 assert_eq!(again,soup,"mesh {n}: same triangles");
 }
}
#[test]
fn default_handles_limit(){
 let mut r=request();r.max_chunk_bytes=None;
 preflight(&r,1,limits::MAX_MESH_BYTES/12).unwrap();
 assert_eq!(preflight(&r,1,limits::MAX_MESH_BYTES/12+1),Err(LARGE));
}
}
