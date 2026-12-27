#![cfg(windows)]
use hyper_lsp_core::{editor::{Action,Editor,Entry},shared::{Runtime,WorkspaceFiles},*};
use hyper_web_lsp::WebAnalysis;
use serde_json::json;
use std::{sync::Arc,path::PathBuf,collections::BTreeMap,time::Instant};
const ROOT:&str="file:///frontend/";
struct Manifest(BTreeMap<String,PathBuf>);
impl WorkspaceFiles for Manifest {
 fn visit(&self,c:&Cancellation,f:&mut dyn FnMut(&str)->Result<()>)->Result<()>{for uri in self.0.keys(){if c.cancelled(){return Err(Error::Cancelled)} f(uri)?;}Ok(())}
 fn read(&self,u:&str)->Result<Arc<str>>{Ok(std::fs::read_to_string(self.0.get(u).ok_or(Error::Denied)?).map_err(|_|Error::Missing)?.into())}
}
#[cfg(feature="persistent")]
#[test]
fn public_manifest(){
 let paths=std::fs::read_to_string("../inputs.txt").unwrap();
 let files=Arc::new(Manifest(paths.lines().map(|path|(format!("{ROOT}{path}"),PathBuf::from("../frontend").join(path))).collect()));
 assert_eq!(files.0.len(),166); // 165 sources plus package.json
 let dir=std::env::temp_dir().join("web61-full-nav");
 std::fs::create_dir(&dir).unwrap();
 let mut baseline=None;
 for round in 0..2{
 let budget=Arc::new(Budget::new(100_000_000));
 let rt=Runtime::open_cached("W",ROOT,budget.clone(),&dir,100_000_000).unwrap();
 let web=WebAnalysis::install(&rt,ROOT,2_000_000).unwrap();
 let p=web.provider_with_files(rt.session("A").unwrap(),files.clone()).unwrap();
 let h=p.attach("W",json!({}),2_000_000).unwrap();
 let c=Cancellation::default();
 let rev=h.revision();
 for limit in [200,17]{
 let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":rev,"requestId":"r","operation":"routes","limit":limit,"query":"/"})).unwrap();
 let start=Instant::now();let mut rows=vec![];let mut pages=0;
 loop{
 let page=p.routes_page(&h,&q,&c).unwrap();
 assert_eq!(page.status,Status::Partial);
 assert!(!page.complete && page.reason.as_ref().is_some_and(|r|!r.is_empty()));
 pages+=1;
 rows.extend(page.items);
 if page.next_cursor.is_none(){break}
 q.cursor=page.next_cursor;
 }
 let exact=rows.iter().filter(|x|x.confidence==Confidence::Exact).count();
 eprintln!("G2 routes round={round} limit={limit} pages={pages} count={} exact={exact} inferred={} parses={} elapsed_us={}",rows.len(),rows.len()-exact,web.parses(),start.elapsed().as_micros());
 assert_eq!((rows.len(),exact),(120,80));
 let expected:Vec<Route>=serde_json::from_str(include_str!("../docs/g2/web-calls.json")).unwrap();
 assert_eq!(expected.len(),17);
 for call in &expected {
  assert!(rows.iter().any(|r|r.uri==call.uri.replace("file:///fixture/",ROOT)&&r.method==call.method&&r.path==call.path&&r.confidence==call.confidence&&r.range==call.range),"{:?}",call);
 }
 eprintln!("G2 labeled Web routes 17/17");
 assert_eq!(pages,if limit==17{8}else{1});
 let value=serde_json::to_value(&rows).unwrap();
 assert_eq!(baseline.get_or_insert_with(||value.clone()),&value);
 }
 let mut matched=0;
 let start=Instant::now();
 for line in include_str!("fixtures/navigation.txt").lines(){
 let v:Vec<_>=line.split_whitespace().collect();
 let num=|i:usize|v[i].parse::<u32>().unwrap();
 let src=format!("{ROOT}src/views/system/{}/index.vue",v[0]);
 let expected=if v[7]=="vue"{src.clone()}else{format!("{ROOT}src/api/system/{}.js",v[0])};
 let doc=Document{uri:src,version:1};
 let at=Position{line:num(1),character:num(2)};
 let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":rev,"requestId":"nav","operation":"definition","document":doc,"position":at})).unwrap();
 let page=collect(&p,&h,&q,&c);
 let item=page.direct(&q).unwrap_or_else(||panic!("{line}: {:?} {:?}",page.status,page.reason));
 assert_eq!(item.uri,expected);
 assert_eq!(item.range,Range{start:Position{line:num(4),character:num(5)},end:Position{line:num(4),character:num(6)}});
 matched+=1;
 if v[3]=="listUser" {
 let e=Editor::new(&h,"A",&||1,Some(&p));
 let hover=e.run(e.query("hover",Some(doc.clone()),Action::Hover(at),10),&c);
 assert!(matches!(&hover.items[..],[Entry::Hover{source,..}] if source.document.uri==expected && source.range==item.range));
 q.operation=Operation::References;q.include_declaration=Some(false);q.limit=Some(1);
 let mut count=0;let mut found=false;
 loop {let refs=collect(&p,&h,&q,&c);assert_eq!(refs.status,Status::Partial);count+=refs.items.len();
 found |= refs.items.iter().any(|x|x.uri==doc.uri && x.range.start.line==247);
 if refs.next_cursor.is_none(){break}q.cursor=refs.next_cursor;}
 eprintln!("G2 listUser hover=true references={count} call_found={found}");
 assert!(found);
 }
 }
 assert_eq!(matched,23);
 let stats=rt.cache_stats().unwrap();
 eprintln!("G2 nav round={round} direct={matched} total_us={} parses={} hits={} writes={} lease_peak={}",start.elapsed().as_micros(),web.parses(),stats.hits,stats.writes,budget.peak());
 if round==1 {assert_eq!(web.parses(),0);assert_eq!(stats.writes,0);}
 crate::mem("active",budget.in_use());p.release(&h,None,"done");drop((h,p));crate::mem("close",budget.in_use());drop(rt);assert_eq!(budget.in_use(),0);crate::mem("exit",budget.in_use());
 }
}
#[test]
fn bound_memory_pressure() {
 use std::sync::atomic::{AtomicUsize,Ordering::SeqCst};
 struct Files(AtomicUsize);
 impl WorkspaceFiles for Files {
  fn visit(&self,_:&Cancellation,f:&mut dyn FnMut(&str)->Result<()>)->Result<()>{f("file:///frontend/user.ts")}
  fn read(&self,uri:&str)->Result<Arc<str>>{
   assert_eq!(uri,"file:///frontend/user.ts");self.0.fetch_add(1,SeqCst);
   Ok("export function getUser() {}\r\n/*😀*/ getUser();".into())
  }
 }
 let budget=Arc::new(Budget::new(4_000_000));
 let rt=Runtime::new("W",ROOT,budget.clone()).unwrap();
 let web=WebAnalysis::install(&rt,ROOT,1_000_000).unwrap();
 let files=Arc::new(Files(AtomicUsize::new(0)));
 let p=web.provider_with_files(rt.session("A").unwrap(),files.clone()).unwrap();
 let h=p.attach("W",json!({}),1_000_000).unwrap();
 let q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":h.revision(),"requestId":"q","operation":"definition","document":{"uri":"file:///frontend/user.ts","version":1},"position":{"line":1,"character":8}})).unwrap();
 let ask=||collect(&p,&h,&q,&Cancellation::default());
 let mut counts=vec![];
 for i in 0..4 {
  if i==2{
   let all=h.reserve(4_000_000).unwrap();
   let denied=ask();
   assert!(!denied.complete && denied.items.is_empty());
   assert_eq!(web.parses(),1);
   drop(all);
  }
  let before=files.0.load(SeqCst);
  let page=ask();
  assert_eq!(page.direct(&q).unwrap().range.start.character,16);
  assert!(files.0.load(SeqCst)>before);
  assert!(h.list().is_empty());
  counts.push(web.parses());
 }
 assert_eq!(counts,[1,1,2,2]);
 eprintln!("G2 pressure counts={counts:?} peak={} retained={} reads={}",budget.peak(),budget.in_use(),files.0.load(SeqCst));
 p.release(&h,None,"done");drop((p,h,rt));assert_eq!(budget.in_use(),0);
}

mod ops {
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
 if self.1 && u.ends_with("/src/api/system/user.js"){s=s.replacen("listUser(query)","listUser(param)",1);}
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
 let sig=if phase==2{"listUser(param)"}else{"listUser(query)"};
 let at=Position{line:247,character:4};
 let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":rev,"requestId":"q","operation":"definition","document":vue,"position":at})).unwrap();
 for name in ["definition","references"]{
 if name=="references"{eprintln!("DEF {phase} parses={} writes={}",web.parses(),rt.cache_stats().unwrap().writes);q.operation=Operation::References;q.include_declaration=Some(false);}
 measure(phase,name,|c|collect(&p,&h,&q,c),|r|{
 if name=="definition"{let x=r.direct(&q).unwrap();assert_eq!(x.uri,api.uri);assert_eq!(x.range.start,Position{line:4,character:16});}
 else {eprintln!("REF {phase} parses={} writes={} items={:?}",web.parses(),rt.cache_stats().unwrap().writes,r.items);assert_eq!(r.items.len(),2);assert!(r.items.iter().any(|i|i.uri==vue.uri&&i.range.start.line==247));assert!(r.next_cursor.is_none());}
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
 crate::mem("active",budget.in_use());p.release(&h,None,"done");drop((h,p));crate::mem("close",budget.in_use());drop(rt);assert_eq!(budget.in_use(),0);crate::mem("exit",budget.in_use());
 }}

#[test]
fn fixture(){
    let body = "<script setup lang='ts'>\r\nimport { users as load } from '@/index';\r\n/*😀*/ load('ok', 'bad');\r\nload('ok', 1);\r\nfunction nested(load:any){load('ok','shadow')}\r\n{ const load=other; load('ok','block') }\r\nload('ok', unknown());\r\n// @ts-expect-error\r\nload('ok','ignored');\r\n</script>";
    let barrel = "export { listUser as users } from './api'";
    let api = "export function listUser(name:string, page:number):void {}";
    let text = concat!(
        "<template>😀 {{ value }}</template>\r\n<script setup lang='ts'>\r\n",
        "function show()\r\n    {\r\n{\r\n",
        "const value = `😀\r\n{ keep }\r\n`;\r\n",
        "/* {\r\n} keep */\r\nreturn value;\r\n}\r\n}\r\n",
        "</script>\r\n<style>.x { color: red }</style>"
    );
    let expected = text
        .replace("    {\r\n{\r\nconst", "{\r\n  {\r\n    const")
        .replace("/* {", "    /* {")
        .replace("return value;\r\n}", "    return value;\r\n  }");


 let fix="<template>;;</template>\r\n<script setup>\r\n/* ;; */ const a='😀;;';; // ;;\r\n</script>";
 let dir=std::env::temp_dir().join("web-editor-fixture");std::fs::create_dir(&dir).unwrap();
 let src=dir.join("src");std::fs::create_dir(&src).unwrap();
 for phase in 0..3{
 let mut paths=BTreeMap::new();
 for (path,code) in [
 ("User.vue",body),("Fix.vue",fix),("Format.vue",text),("src/index.ts",barrel),
 ("src/api.ts",if phase==2{"export function listUser(name:string, page:unknown):void {}"}else{api}),
 ("vite.config.js","import {defineConfig} from 'vite'; import path from 'node:path'; export default defineConfig({ resolve:{alias:{'@':path.resolve(__dirname,'./src')}} })"),
 ("src/types.ts","export interface Api {} export class Base { run(n:number): void {} }"),
 ("src/barrel.ts","export { Api as UserApi, Base as Parent } from './types'"),
 ("app.ts","import {UserApi, Parent} from '@/barrel'; class User extends Parent implements UserApi {override run(n:number): void {}}"),
 ("elsewhere.ts","export interface UserApi {} export class Parent { run(n:number): void {} }")
 ]{
 let file=dir.join(path);if phase==0||phase==2&&path=="src/api.ts"{std::fs::write(&file,code).unwrap();}
 paths.insert(doc(path).uri,file);}
 let files=Arc::new(Input(paths,false));
 let budget=Arc::new(Budget::new(100_000_000));let db=dir.join("cache");if phase==0{std::fs::create_dir(&db).unwrap();}
 let rt=Runtime::open_cached("W",ROOT,budget.clone(),&db,100_000_000).unwrap();
 let web=WebAnalysis::install(&rt,ROOT,2_000_000).unwrap();
 let p=web.provider_with_files(rt.session("A").unwrap(),files).unwrap();
 let h=p.attach("W",json!({}),2_000_000).unwrap();
 let g=||h.revision();let e=Editor::new(&h,"A",&g,Some(&p));
 let mut action=None;
 for name in ["arg","semicolon","repair","format"]{
 let (d,act)=match name {
 "arg"=>(doc("User.vue"),Action::Diagnostics(Scope::File)),
 "semicolon"=>(doc("Fix.vue"),Action::Diagnostics(Scope::File)),
 "repair"=>(doc("Fix.vue"),action.take().unwrap()),
 _=>(doc("Format.vue"),Action::Format{selection:None,newline:"\r\n".into(),style:"default".into()})};
 measure(phase,name,|c|e.run(e.query(name,Some(d.clone()),act.clone(),20),c),|r|{
 match (name,&r.items[..]){
 ("arg",[]) if phase==2=>{},
 ("arg",[Entry::Diagnostic{rule,location,fix_ids,..}]) if phase<2=>{assert_eq!(rule,"web.incompatible-argument");assert!(fix_ids.is_empty());assert_eq!(location.range.start,position(body,body.find("'bad'").unwrap()).unwrap());},
 ("semicolon",[Entry::Diagnostic{id,location,..}])=>action=Some(Action::CodeActions{diagnostic_id:id.clone(),range:location.range}),
 ("repair",[Entry::CodeAction{edits,..}])=>assert_eq!(apply_edits(fix,edits).unwrap(),fix.replace("';; //","'; //")),
 ("format",[Entry::Format{edits,..}])=>assert_eq!(apply_edits(text,edits).unwrap(),expected),
 _=>panic!("{name} {:?} {:?}",r.status,r.items)}
 r.status.clone()},|r|r.status.clone());
 }
 let v=Hosted::new(&h,"A",&g,Some(&p));
 for (path,other,kinds) in [("app.ts","src/types.ts",[RelationKind::Implements,RelationKind::Override]),("src/types.ts","app.ts",[RelationKind::ImplementedBy,RelationKind::OverriddenBy])]{
 measure(phase,path,|c|v.relations(&v.query(path,doc(path),None,20),c),|r|{
 assert_eq!(r.status,Status::Partial);assert_eq!(r.items.len(),2);
 for kind in &kinds{assert!(r.items.iter().any(|i|i.kind==*kind&&i.target.document==doc(other)));}
 r.status.clone()},|r|r.status.clone());
 }
 let stats=rt.cache_stats().unwrap();eprintln!("FIXTURE {phase} parses={} hits={} writes={} peak={}",web.parses(),stats.hits,stats.writes,budget.peak());
 if phase>0{assert_eq!(web.parses(),(phase-1) as usize);}
 crate::mem("active",budget.in_use());p.release(&h,None,"done");drop((h,p));crate::mem("close",budget.in_use());drop(rt);assert_eq!(budget.in_use(),0);crate::mem("exit",budget.in_use());
 }}
}
mod unbound {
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
 if u.ends_with("/src/views/system/user/index.vue"){s=s.replace("function handleStatusChange(row) {","function handleStatusChange(row) {\r\n  const listUser=()=>1; listUser();\r\n  {let listUs=1; log(listUs)}").replace("listUser, resetUserPwd","resetUserPwd").replace("`user_${new Date().getTime()}.xlsx`","`listUs ${new Date().getTime()} ${`listUser ${stamp}`} listUsers.xlsx`").replace("listUser(proxy.","// 😀 listUs listUser\r\n  const tip='listUsers listUs'\r\n  listUs(proxy.");}
 if self.1 && u.ends_with("/src/api/system/user.js"){s=s.replacen("listUser(query)","listUsers(query)",1);}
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
fn auto(){
 let dir=std::env::temp_dir().join("web-ops-auto");std::fs::create_dir(&dir).unwrap();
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

 let body=files.read(&vue.uri).unwrap();
 assert!(body.contains("const listUser=()=>1;"));
 let at=position(&body,body.find("listUs(proxy.").unwrap()+6).unwrap();
 if phase==1 {for literal in ["listUs listUser","listUs'","listUs ${new Date()"]{
 let pos=position(&body,body.find(literal).unwrap()+6).unwrap();
 let page=e.run(e.query("in-literal",Some(vue.clone()),Action::Completion{position:pos,trigger:None},200),&Cancellation::default());
 assert_eq!(page.status,Status::Partial);assert!(page.items.is_empty());
 }
 }
 let wanted=if phase==2{"listUsers"}else{"listUser"};
 measure(phase,"unbound",|c|e.run(e.query("auto",Some(vue.clone()),Action::Completion{position:at,trigger:None},200),c),|r|{
 assert_eq!(r.status,Status::Partial);
 let edits:Vec<_>=r.items.iter().filter_map(|entry|match entry{
 Entry::Completion{label,replace,imports,..} if label==wanted=>Some((replace,imports)),_=>None}).collect();
 assert_eq!(edits.len(),1,"{:?} {:?}",r.status,r.items);
 let (replace,imports)=edits[0];assert_eq!(imports.len(),1);
 let changed=apply_edits(&body,&[replace.clone(),imports[0].clone()]).unwrap();
 assert!(changed.contains(&format!("import {{ {wanted} }} from '@/api/system/user';")));
 assert!(changed.contains(&format!("{wanted}(proxy.")));
 let restored=changed.replacen(&imports[0].insert,"",1).replace(&format!("{wanted}(proxy."),"listUs(proxy.");
 assert_eq!(restored,body.as_ref());
 r.status.clone()},|r|r.status.clone());
 let s=rt.cache_stats().unwrap();eprintln!("AUTO {phase} parses={} hits={} writes={} peak={}",web.parses(),s.hits,s.writes,budget.peak());
 if phase>0 {assert_eq!(web.parses(),(phase-1) as usize);assert_eq!(s.writes,u64::from(phase-1));}
 crate::mem("active",budget.in_use());p.release(&h,None,"done");drop((h,p));crate::mem("close",budget.in_use());drop(rt);assert_eq!(budget.in_use(),0);crate::mem("exit",budget.in_use());
 }}
}
fn mem(stage:&str,live:usize){
 #[link(name="psapi")]
 unsafe extern "system" {fn GetProcessMemoryInfo(p:isize,m:*mut u8,n:u32)->i32;}
 #[repr(C)] #[derive(Default)]
 struct Info{size:u32,faults:u32,peak:usize,ws:usize,other:[usize;7]}
 let mut m=Info::default();
 m.size=std::mem::size_of::<Info>() as u32;
 assert_ne!(unsafe{GetProcessMemoryInfo(-1,(&mut m as *mut Info).cast(),m.size)},0);
 eprintln!("MEM {stage} lease={live} ws={} peak_ws={} private={}",m.ws,m.peak,m.other[6]);
}
