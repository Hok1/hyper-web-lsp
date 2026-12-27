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
 let _read=hyper_web_lsp::ticks::start(1);let mut s=std::fs::read_to_string(self.0.get(u).ok_or(Error::Denied)?).map_err(|_|Error::Missing)?;
 if self.1 && u.ends_with("/src/api/system/user.js"){s=s.replacen("listUser(query)","listUser(filters)",1);}
 Ok(s.into())}
}
fn doc(p:&str)->Document{Document{uri:format!("{ROOT}{p}"),version:1}}

#[test]fn phases(){
for round in 0..3{for disk in [false,true]{for op in ["refs","forward","reverse"]{
 let dir=std::env::temp_dir().join(format!("measure-{round}-{disk}-{op}"));std::fs::create_dir(&dir).unwrap();
 let input=std::fs::read_to_string("../inputs.txt").unwrap();
 let mut paths:BTreeMap<_,_>=input.lines().map(|path|(format!("{ROOT}{path}"),PathBuf::from("../frontend").join(path))).collect();
 assert_eq!(paths.len(),166);
 if op!="refs" {for (path,code) in [
 ("src/types.ts","export interface Api {} export class Base { run(n:number): void {} }"),
 ("src/barrel.ts","export { Api as UserApi, Base as Parent } from './types'"),
 ("app.ts","import {UserApi, Parent} from '@/barrel'; class User extends Parent implements UserApi {override run(n:number): void {}}"),
 ("elsewhere.ts","export interface UserApi {} export class Parent { run(n:number): void {} }")

 ]{let file=dir.join(path.replace('/',"_"));std::fs::write(&file,code).unwrap();paths.insert(doc(path).uri,file);}}
 let files=Arc::new(Input(paths,false));
 let budget=Arc::new(Budget::new(100_000_000));
 let rt=if disk{Runtime::open_cached("W",ROOT,budget.clone(),&dir,100_000_000).unwrap()}else{Runtime::new("W",ROOT,budget.clone()).unwrap()};
 let web=WebAnalysis::install(&rt,ROOT,2_000_000).unwrap();
 let p=web.provider_with_files(rt.session("A").unwrap(),files).unwrap();
 let h=p.attach("W",json!({}),2_000_000).unwrap();
 let rev=h.revision();let g=||rev;let v=Hosted::new(&h,"A",&g,Some(&p));
 let c=Cancellation::default();
 let vue=doc("src/views/system/user/index.vue");
 let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":rev,"requestId":"q","operation":"definition","document":vue,"position":{"line":247,"character":4}})).unwrap();
 if op=="refs"{assert_eq!(collect(&p,&h,&q,&c).direct(&q).unwrap().uri,doc("src/api/system/user.js").uri);q.operation=Operation::References;q.include_declaration=Some(false);}
 for n in 0..2{
 let before=web.parses();let writes=||if disk{rt.cache_stats().unwrap().writes}else{0};let w=writes();
 hyper_web_lsp::ticks::take();let t=Instant::now();
 if op=="refs"{let r=collect(&p,&h,&q,&c);assert_eq!(r.status,Status::Partial);assert_eq!(r.items.len(),2);assert!(r.items.iter().any(|i|i.uri==vue.uri&&i.range.start.line==247));}
 else{let (path,other,kinds)=if op=="forward"{("app.ts","src/types.ts",[RelationKind::Implements,RelationKind::Override])}else{("src/types.ts","app.ts",[RelationKind::ImplementedBy,RelationKind::OverriddenBy])};
 let r=v.relations(&v.query(path,doc(path),None,20),&c);assert_eq!(r.status,Status::Partial);assert_eq!(r.items.len(),2);for k in kinds{assert!(r.items.iter().any(|i|i.kind==k&&i.target.document==doc(other)));}}
 let elapsed=t.elapsed().as_micros();let counts=hyper_web_lsp::ticks::take();eprintln!("PH {round} {disk} {op} {n} {elapsed} {} {} {} {counts:?}",web.parses()-before,writes()-w,budget.peak());
 if n==1 && (disk || op=="refs") {assert_eq!(web.parses(),before);}
 }
 p.release(&h,None,"done");drop((p,h,rt));assert_eq!(budget.in_use(),0);
}}}}
