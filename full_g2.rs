#![cfg(all(windows,feature="persistent"))]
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
 assert_eq!(rows.len(),120);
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
 p.release(&h,None,"done");drop((h,p,rt));assert_eq!(budget.in_use(),0);
 }
}