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
 let mut s=std::fs::read_to_string(self.0.get(u).ok_or(Error::Denied)?).map_err(|_|Error::Missing)?;
 if self.1 && u.ends_with("/src/api/system/user.js"){s=s.replacen("listUser(query)","listUser(filters)",1);}
 Ok(s.into())}
}
fn doc(p:&str)->Document{Document{uri:format!("{ROOT}{p}"),version:1}}
fn measure<T>(phase:u32,name:&str,mut run:impl FnMut(&Cancellation)->T,mut check:impl FnMut(&T)->Status, status:impl Fn(&T)->Status){
 let stop=Cancellation::default();stop.cancel();assert_eq!(status(&run(&stop)),Status::Cancelled,"cancel {name}");
 let c=Cancellation::default();
 let mut xs=vec![];let mut s=None;
 for _ in 0..if phase==1{20}else{1}{
 let t=Instant::now();let result=run(&c);let elapsed=t.elapsed().as_micros();
 let got=check(&result);assert_eq!(*s.get_or_insert(got.clone()),got);xs.push(elapsed);
 }
 let raw=xs.clone();xs.sort_unstable();
 eprintln!("OP {phase} {name} {s:?} {} {raw:?}",xs[if phase==1{18}else{0}]);
}
#[test]
fn original(){
 let dir=std::env::temp_dir().join("web-ops");std::fs::create_dir(&dir).unwrap();
 for phase in 0..3 {
 let input=std::fs::read_to_string("../inputs.txt").unwrap();
 let files=Arc::new(Input(input.lines().map(|path|(format!("{ROOT}{path}"),PathBuf::from("../frontend").join(path))).collect(),phase==2));assert_eq!(files.0.len(),166);
 let budget=Arc::new(Budget::new(100_000_000));
 let rt=Runtime::open_cached("W",ROOT,budget.clone(),&dir,100_000_000).unwrap();
 let web=WebAnalysis::install(&rt,ROOT,2_000_000).unwrap();
 let p=web.provider_with_files(rt.session("A").unwrap(),files.clone()).unwrap();
 let h=p.attach("W",json!({}),2_000_000).unwrap();
 let rev=h.revision();let g=||rev;let e=Editor::new(&h,"A",&g,Some(&p));
 let vue=doc("src/views/system/user/index.vue");let api=doc("src/api/system/user.js");
 let sig=if phase==2{"listUser(filters)"}else{"listUser(query)"};
 let at=Position{line:247,character:4};
 let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":rev,"requestId":"q","operation":"definition","document":vue,"position":at})).unwrap();
 for name in ["definition","references"]{
 if name=="references"{q.operation=Operation::References;q.include_declaration=Some(false);}
 measure(phase,name,|c|collect(&p,&h,&q,c),|r|{
 if name=="definition"{let x=r.direct(&q).unwrap();assert_eq!(x.uri,api.uri);assert_eq!(x.range.start,Position{line:4,character:16});}
 else {assert_eq!(r.items.len(),2);assert!(r.items.iter().any(|i|i.uri==vue.uri&&i.range.start.line==247));assert!(r.next_cursor.is_none());}
 r.status.clone()},|r|r.status.clone());
 }
 for (name,d,act) in [
 ("hover",&vue,Action::Hover(at)),("signature",&vue,Action::SignatureHelp(Position{line:247,character:11})),
 ("api_completion",&api,Action::Completion{position:Position{line:4,character:21},trigger:None}),
 ("import_completion",&vue,Action::Completion{position:Position{line:247,character:7},trigger:None})]{
 measure(phase,name,|c|e.run(e.query(name,Some(d.clone()),act.clone(),200),c),|r|{
 assert_eq!(r.status,Status::Partial);
 let ok=match name{
 "hover"=>matches!(&r.items[..],[Entry::Hover{source,signature,..}] if source.document==api && signature==sig && source.range.start.line==4),
 "signature"=>matches!(&r.items[..],[Entry::SignatureHelp{signatures,active_parameter:Some(0),..}] if signatures==&[sig]),
 _=>r.items.iter().any(|x|matches!(x,Entry::Completion{label,replace,..} if label=="listUser" && replace.expected=="listUser"))
 };assert!(ok,"{name} {:?}",r.items.first());r.status.clone()},|r|r.status.clone());
 }
 let s=rt.cache_stats().unwrap();
 eprintln!("FULL {phase} parses={} hits={} writes={} peak={}",web.parses(),s.hits,s.writes,budget.peak());
 if phase>0 {assert_eq!(web.parses(),(phase-1) as usize);assert_eq!(s.writes,u64::from(phase-1));}
 p.release(&h,None,"done");drop((h,p,rt));assert_eq!(budget.in_use(),0);
 }}
