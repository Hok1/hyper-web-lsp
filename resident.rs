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
fn resident(){
 for disk in [false,true] {for round in 0..if disk{4}else{3} {
 let dir=std::env::temp_dir().join(format!("web992-{disk}-{round}"));std::fs::create_dir(&dir).unwrap();
 for phase in 0..if disk{3}else{1} {
 let start=Instant::now();
 let input=std::fs::read_to_string("../inputs.txt").unwrap();
 let files=Arc::new(Input(input.lines().map(|path|(format!("{ROOT}{path}"),PathBuf::from("../frontend").join(path))).collect(),phase==2));assert_eq!(files.0.len(),166);
 let budget=Arc::new(Budget::new(100_000_000));

 let saved=files.0.keys().map(|uri|Change::Saved{uri:uri.clone(),text:files.read(uri).unwrap()}).collect::<Vec<_>>();
 let io=start.elapsed().as_micros();let start=Instant::now();
 let rt=if disk{Runtime::open_cached("W",ROOT,budget.clone(),&dir,100_000_000).unwrap()}else{Runtime::new("W",ROOT,budget.clone()).unwrap()};
 let web=WebAnalysis::install(&rt,ROOT,2_000_000).unwrap();
 let session=rt.session("A").unwrap();rt.apply(&saved).unwrap();
 let p=web.provider(session).unwrap();
 let h=p.attach("W",json!({}),20_000_000).unwrap();
 eprintln!("START {disk} {round} {phase} io={io} setup={}",start.elapsed().as_micros());
 let rev=h.revision();let g=||rev;let e=Editor::new(&h,"A",&g,Some(&p));
 if round==3 && phase==0 {let rebuild=Instant::now();let v=Hosted::new(&h,"A",&g,Some(&p));let mut indexed=0;for uri in files.0.keys().filter(|x|!x.ends_with(".json")){let d=Document{uri:uri.clone(),version:1};let o=v.structure(&v.query("outline",d,None,200),&Cancellation::default());assert!(matches!(o.status,Status::Ok|Status::Partial),"{uri} {:?}",o.status);indexed+=1;}assert_eq!(indexed,165);eprintln!("READY {} {} {} {}",indexed,web.parses(),rt.cache_stats().unwrap().writes,rebuild.elapsed().as_micros());}
 let vue=doc("src/views/system/user/index.vue");let api=doc("src/api/system/user.js");
 let sig=if phase==2{"listUser(param)"}else{"listUser(query)"};
 let at=Position{line:247,character:4};
 let mut q:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","sessionId":"A","revision":rev,"requestId":"q","operation":"definition","document":vue,"position":at,"limit":50})).unwrap();
 for name in ["definition","references"]{
 if name=="references"{eprintln!("DEF {} {} {}",web.parses(),budget.peak(),rt.cache_stats().map_or(0,|s|s.writes));q.operation=Operation::References;q.include_declaration=Some(false);}
 measure(phase,name,|c|{let x=collect(&p,&h,&q,c);if !c.cancelled()&&name=="references"{eprintln!("ROWS {:?}",x.items);}x},|r|{
 if name=="definition"{let x=r.direct(&q).unwrap();assert_eq!(x.uri,api.uri);assert_eq!(x.range.start,Position{line:4,character:16});}
 else {assert_eq!(r.items.len(),2);assert!(r.items.iter().any(|i|i.uri==vue.uri&&i.range.start.line==247));assert!(r.next_cursor.is_none());}
 r.status.clone()},|r|r.status.clone());
 }
 eprintln!("AFTER {} {} {}",web.parses(),budget.peak(),rt.cache_stats().map_or(0,|s|s.writes));
 let warm=Instant::now();
 q.operation=Operation::Definition;q.include_declaration=None;
 assert!(collect(&p,&h,&q,&Cancellation::default()).direct(&q).is_some());
 eprintln!("WARM {} {}",warm.elapsed().as_micros(),web.parses());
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

 let mut routes:Request=serde_json::from_value(json!({"contract":"H1","workspaceId":"W","revision":rev,"sessionId":"A","requestId":"r","operation":"routes","query":"/","limit":17})).unwrap();
 let mut rows=vec![];let mut pages=0;
 loop {let page=p.routes_page(&h,&routes,&Cancellation::default()).unwrap();assert_eq!(page.status,Status::Partial);rows.extend(page.items);pages+=1;routes.cursor=page.next_cursor;if routes.cursor.is_none(){break;}}
 assert_eq!((pages,rows.len(),rows.iter().filter(|x|x.confidence==Confidence::Exact).count()),(8,120,80));
 eprintln!("END {} {} {}",web.parses(),budget.peak(),rt.cache_stats().map_or(0,|s|s.writes));
 if phase>0{assert_eq!(web.parses(),(phase-1) as usize);}

 let c=Cancellation::default();
 q.operation=Operation::References;q.include_declaration=Some(false);
 let full=collect(&p,&h,&q,&c);assert_eq!(full.status,Status::Partial);assert_eq!(full.items.len(),2);
 q.limit=Some(1);
 let first=collect(&p,&h,&q,&c);assert_eq!(first.status,Status::Partial);assert!(!first.complete);assert_eq!(first.items,full.items[..1]);
 q.cursor=Some(first.next_cursor.unwrap());
 let tail=collect(&p,&h,&q,&c);assert_eq!(tail.status,Status::Partial);assert!(!tail.complete);assert_eq!(tail.items,full.items[1..]);assert!(tail.next_cursor.is_none());
 eprintln!("PAGES {} {} {}",web.parses(),budget.peak(),rt.cache_stats().map_or(0,|s|s.writes));
 p.release(&h,None,"done");drop((h,p,rt));assert_eq!(budget.in_use(),0);
 }}}}