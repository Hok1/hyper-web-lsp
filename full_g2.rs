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
 p.release(&h,None,"done");drop((h,p,rt));assert_eq!(budget.in_use(),0);
 }}
