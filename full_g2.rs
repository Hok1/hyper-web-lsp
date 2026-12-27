#![cfg(windows)]
use hyper_lsp_core::{editor::*,hosted::{Hosted,RelationKind},shared::{Runtime,WorkspaceFiles},*};
use hyper_web_lsp::WebAnalysis;
use serde_json::json;
use std::{sync::Arc,path::PathBuf,collections::BTreeMap,time::Instant};
const ROOT:&str="file:///frontend/";

struct Input(BTreeMap<String,PathBuf>,bool);
impl WorkspaceFiles for Input {
 fn visit(&self,c:&Cancellation,f:&mut dyn FnMut(&str)->Result<()>)->Result<()>{for uri in self.0.keys(){if c.cancelled(){return Err(Error::Cancelled)} f(uri)?;}Ok(())}
 fn read(&self,u:&str)->Result<Arc<str>>{
 let _t=hyper_web_lsp::perf::start(6);let mut s=std::fs::read_to_string(self.0.get(u).ok_or(Error::Denied)?).map_err(|_|Error::Missing)?;
 if self.1 && u.ends_with("/src/api/system/user.js"){s=s.replacen("listUser(query)","listUser(filters)",1);}
 Ok(s.into())}
}
fn doc(p:&str)->Document{Document{uri:format!("{ROOT}{p}"),version:1}}
#[test]
fn measure(){
 for trial in 0..3{
 let dir=std::env::temp_dir().join(format!("web-nav-{trial}"));std::fs::create_dir(&dir).unwrap();
 for phase in if trial==1{[2,3,4,0,1]}else{[0,1,2,3,4]}{
 if phase==1{continue}

 let input=std::fs::read_to_string("../inputs.txt").unwrap();
 let files=Arc::new(Input(input.lines().map(|path|(format!("{ROOT}{path}"),PathBuf::from("../frontend").join(path))).collect(),phase==4));assert_eq!(files.0.len(),166);
 let budget=Arc::new(Budget::new(100_000_000));
 let rt=if phase==0{Runtime::new("W",ROOT,budget.clone()).unwrap()}else{Runtime::open_cached("W",ROOT,budget.clone(),&dir,100_000_000).unwrap()};
 let web=WebAnalysis::install(&rt,ROOT,2_000_000).unwrap();
 let p=web.provider_with_files(rt.session("A").unwrap(),files.clone()).unwrap();
 let h=p.attach("W",json!({}),2_000_000).unwrap();
 let rev=h.revision();let g=||rev;let e=Editor::new(&h,"A",&g,Some(&p));
 let vue=doc("src/views/system/user/index.vue");let api=doc("src/api/system/user.js");
 let sig=if phase==2{"listUser(filters)"}else{"listUser(query)"};
 let at=Position{line:247,character:4};
 let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":rev,"requestId":"q","operation":"definition","document":vue,"position":at})).unwrap();

 for i in 0..2 {
 let t=Instant::now();let r=collect(&p,&h,&q,&Cancellation::default());let us=t.elapsed().as_micros();
 let x=r.direct(&q).unwrap();assert_eq!(x.uri,api.uri);assert_eq!(x.range.start,Position{line:4,character:16});
 let (counts,unique,files)=hyper_web_lsp::tally::take();let stats=rt.cache_stats().ok().map(|s|(s.hits,s.writes));
 eprintln!("DEF {trial} {phase} {i} {us} {:?} {counts:?} {unique} {files} {stats:?} {}",hyper_web_lsp::perf::take(),budget.peak());
 assert_eq!(unique,counts.iter().sum::<usize>());assert_eq!(files,if i==1||phase==3{0}else if phase==4{1}else{164});assert_eq!(hyper_web_lsp::tally::files(),if i==1||phase==3{0}else if phase==4{1}else{165});
 }
 p.release(&h,None,"done");drop((h,p,rt));assert_eq!(budget.in_use(),0);
 }}}
