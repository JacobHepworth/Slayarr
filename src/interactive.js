// Interactive Search: the releases for one film, episode or season in a window of their own.
const releaseColumns={
 '':[column('protocol','Source',true),column('age','Age',true),column('title','Title',true),column('indexer','Indexer',true),column('history','History',true),column('size','Size',true),column('peers','Peers',true),column('languages','Language',true),
  column('qualityWeight','Quality',true),column('customFormatScore','Score',true),column('indexerFlags','Flags',true),column('rejections','Rejections',true),column('releaseWeight','Grab',true)]
}
releaseColumns.movie=releaseColumns[''];releaseColumns.series=releaseColumns[''].toSpliced(3,0,column('scene','Scene Info',true,false))
// These always sort the same way around.
const steadySorts=['history','rejections','releaseWeight']
const releaseSort={sort:'releaseWeight',down:false}
const wordsOf=code=>{const text=code.replace(/([A-Z])/g,' $1').trim();return text[0].toUpperCase()+text.slice(1)}
// Both apps' answers in one shape, with what filters compare in `facts`.
function readRelease(x,kind,flagNames){
 const tv=kind==='series',r=tv?x.release:x,p=tv?x.parsedInfo:x,why=tv?x.decision.rejections:(x.rejections||[]).map(message=>({message,reason:/blocklisted/i.test(message)?'blocklisted':''}))
 const out={...x,...r,id:x.id,kind,parsed:p,quality:p.quality,languages:x.languages||[],customFormats:x.customFormats||[],why,blocked:why.some(w=>w.reason==='blocklisted'),
  flags:tv?flagNames.filter(f=>r.indexerFlags&f.id).map(f=>f.name):r.indexerFlags||[],wanted:tv?x.episodeRequested:x.movieRequested,state:'',error:''}
 out.facts={title:out.title,age:r.age||0,protocol:r.protocol,indexerId:r.indexerId,size:r.size||0,seeders:r.seeders||0,peers:(r.seeders||0)+(r.leechers||0),quality:out.quality?.quality.id,languages:out.languages.map(l=>l.name),customFormatScore:x.customFormatScore||0,
  rejectionCount:why.length,rejections:why.map(w=>w.reason),fullSeason:!!p.fullSeason,multiSeason:!!p.fullSeason&&(p.seasonNumbers||[]).length>1,episodeRequested:!!x.episodeRequested,movieRequested:!!x.movieRequested}
 return out
}
function releaseOrder(x,key){
 const last=n=>n?0:1e6
 return {age:()=>x.ageMinutes||0,peers:()=>(x.seeders||0)*1e6+(x.leechers||0),title:()=>x.title.toLowerCase(),indexer:()=>(x.indexer||'').toLowerCase(),
  languages:()=>x.languages.length>1?'￾':x.languages[0]?.id>0?x.languages[0].name:'￿',indexerFlags:()=>x.releaseWeight+last(x.flags.length),rejections:()=>x.releaseWeight+last(!x.why.length),
  history:()=>x.releaseWeight+last(x.history||x.blocked)}[key]?.()??x[key]??0
}
function sortReleases(rows,{sort,down}){
 const keyed=rows.map(x=>[releaseOrder(x,sort),x]),turn=down&&!steadySorts.includes(sort)?-1:1
 return keyed.sort((a,b)=>turn*(a[0]<b[0]?-1:a[0]>b[0]?1:0)||a[1].releaseWeight-b[1].releaseWeight).map(k=>k[1])
}
const counted=(n,unit,digits=0)=>{const v=Number(n.toFixed(digits));return v+' '+unit+(v===1?'':'s')}
function ageOf({age=0,ageHours=0,ageMinutes=0}){return age<2&&ageHours?ageHours<2&&ageMinutes?counted(ageMinutes,'minute'):counted(ageHours,'hour',1):counted(age,'day')}
const numbersOf=(seasons=[],episodes=[],absolute=[])=>{
 const span=all=>all.length>1?all[0]+'-'+all.at(-1):String(all[0])
 return episodes.length?seasons[0]+'x'+span(episodes):absolute.length?span(absolute):seasons.length?seasonNumbers(seasons):''
}
// How the numbers in the name of a release differ from those in the library.
function sceneCell(x){
 const p=x.parsed,mapped=[...new Set((x.mappedEpisodeInfo||[]).map(e=>e.seasonNumber))].sort((a,b)=>a-b)
 if(p.isDaily)return ''
 const own=numbersOf(p.seasonNumbers,p.episodeNumbers,p.absoluteEpisodeNumbers),here=p.fullSeason?numbersOf(mapped):numbersOf(mapped,x.mappedEpisodeNumbers),differs=p.episodeNumbers?.length||p.fullSeason?own!==here:p.absoluteEpisodeNumbers?.length?own!==numbersOf([],[],x.mappedAbsoluteEpisodeNumbers):false
 if(!differs&&x.wanted&&!x.sceneMapping)return ''
 const say=!mapped.length?'The series or episode is not known.':!x.wanted?'This is not the episode or season that was searched for.':''
 return iconButton('Info','Scene Info',()=>aside(x,'Scene Info',factList([['Mapping',x.sceneMapping?.title],['Release',own||'Unknown'],['TMDB',here||'Unknown']]),say?el('p',say):''),'state'+(say?' warned':' waits'))
}
// A window over the results, with a way back to them.
let showResults
function aside(x,title,...nodes){popup(title,raw(el('p',x.title)),...nodes);$('back').onclick=()=>showResults();$('back').hidden=false}
const releaseCells={
 protocol:sharedCells.protocol,age:[x=>{const n=el('span',ageOf(x),'unbroken');n.title=x.publishDate?moment(x.publishDate):'';return n}],
 title:[x=>{if(!/^https?:/.test(x.infoUrl||''))return x.title;const a=el('a',x.title);a.href=x.infoUrl;a.target='_blank';a.rel='noopener noreferrer';return a},true],
 scene:[sceneCell],indexer:[x=>x.indexer||'',true],size:[x=>el('span',size(x.size||0),'unbroken')],
 history:[x=>{
  const out=[],mark=(...a)=>out.push(calendarMark(...a)),{grabbed,failed}=x.history||{}
  if(x.history)mark('Download',failed?'Failed at '+moment(failed):'Grabbed at '+when(grabbed),failed?'failed':'')
  if(x.blocked)mark('Ignore',failed?'Blocklisted at '+moment(failed):'Blocklisted','failed')
  return block('marks',...out)
 }],
 peers:[x=>{
  if(x.protocol!=='torrent')return ''
  const {seeders:s,leechers:l}=x,n=badge((s??'-')+' / '+(l??'-'),s>50?'good':s>10?'blue':s>0?'warn':'bad'),part=(v,unit)=>v==null?'Unknown '+unit+'s':counted(v,unit)
  n.className+=' unbroken';n.title=part(s,'seeder')+', '+part(l,'leecher');return n
 }],
 languages:[languagesCell],qualityWeight:[x=>qualityCell(x,false)],customFormatScore:[scoreCell],
 indexerFlags:[x=>x.flags.length?iconButton('Flag','Indexer flags: '+x.flags.join(', '),()=>aside(x,'Indexer Flags',raw(block('messages',...x.flags.map(f=>el('span',f))))),'state'):''],
 rejections:[x=>x.why.length?iconButton('Warn','Release Rejected: '+x.why.map(w=>w.message).join(' • '),()=>aside(x,'Release Rejected',block('messages',...x.why.map(w=>el('span',w.message)))),'state failed'):''],
 releaseWeight:[(x,me)=>{
  const [name,tone]=x.state==='grabbed'?['Added to download queue',' done']:x.state==='failed'?[x.error,' failed']:['Add to download queue','']
  return actions(iconButton('Download',name,()=>me.grab(x),'grab'+tone),iconButton('Person','Override and add to download queue',()=>overrideRelease(x,me)))
 }]
}
const releaseFilters={
 movie:[['all','All',[]]],
 series:[['all','All',[]],['season-pack','Season Pack',[only('fullSeason',true)]],['not-season-pack','Not Season Pack',[only('fullSeason',false)]]]
}
function releaseFields(kind){
 const tv=kind==='series'
 return [['title','Title','string'],['age','Age','number'],['protocol','Protocol','exact',()=>[['usenet','Usenet'],['torrent','Torrent']]],['indexerId','Indexer','exact',d=>d.indexers],['size','Size','number','bytes'],['seeders','Seeders','number'],['peers','Peers','number'],
  ['quality','Quality','exact',d=>d.qualities],['languages','Languages','array',found(x=>x.facts.languages)],['customFormatScore','Custom format score','number'],['rejectionCount','Rejection count','number'],
  ...tv?[['rejections','Rejections','array',d=>found(x=>x.facts.rejections)(d).map(([v])=>[v,wordsOf(v)])],['fullSeason','Season pack','exact',yesNo],['multiSeason','Multi-season pack','exact',yesNo],['episodeRequested','Episode requested','exact',yesNo]]:[['movieRequested','Movie requested','exact',yesNo]]]
}
const qualityRows=async kind=>(await api('call',{kind,method:'GET',path:'qualitydefinition'})).map(d=>[d.quality.id,d.quality.name])
// `want` names the title as its app does: a movieId, an episodeId, or a seriesId with a seasonNumber.
// `inside` puts the results into another window: it gets them, and whether that window has to be shown again first.
async function interactiveSearch(kind,want,name,inside){
 const list='releases-'+kind,store='releases-'+(want.seriesId?'season':kind),choice={arranged:releaseColumns[kind].map(c=>[c[0],true]),filter:lastChoices(store).filter||(want.seriesId?'season-pack':'all')}
 Object.defineProperties(choice,{sort:{get:()=>releaseSort.sort},down:{get:()=>releaseSort.down&&!steadySorts.includes(releaseSort.sort)}})
 const keep=()=>keepLast(store,{filter:choice.filter}),ask=(path,query)=>api('call',{kind,method:'GET',path,...query&&{query:String(new URLSearchParams(query))}})
 let rows,known={filters:[]},flags=[],failure='',words=''
 const title='Interactive Search - '+name,body=block('releases'),show=again=>{if(inside)inside(body,again!==false);else{popup(title,body);$('modal').classList.add('wide')}draw()}
 const me={kind,want,async grab(x,extra){
  if(!extra){
   if(!x.downloadAllowed&&!confirm((kind==='movie'?'Slayarr cannot tell which movie this release is for':'Slayarr cannot tell which series and episode this release is for')+', and may not be able to import it. Grab “'+x.title+'” anyway?'))return
   extra=x.downloadAllowed?{}:kind==='movie'?want:{searchInfo:want}
  }
  try{await api('call',{kind,method:'POST',path:'release',body:JSON.stringify({id:x.id,...extra})});x.state='grabbed';x.error=''}
  catch(e){x.state='failed';x.error=e.message;throw e}
  finally{if(body.isConnected)draw()}
 }}
 async function reload(){known=await api('list-options',{list});show()}
 function draw(){
  if(failure)return body.replaceChildren(el('p',failure,'error'))
  if(!rows)return body.replaceChildren(el('p','Searching…'))
  if(!rows.length)return body.replaceChildren(el('p','No results found'))
  const rules=[...releaseFilters[kind].map(([key,name,terms])=>({key,name,terms})),...known.filters.map(f=>({key:'own-'+f.id,name:f.label,terms:f.filters}))]
  if(!rules.some(r=>r.key===choice.filter))choice.filter='all'
  const own={fields:releaseFields(kind),rows:known.filters,choice,keep,again:reload,save:f=>api('save-library-filter',{kind:list,...f}),remove:id=>api('delete-library-filter',{kind:list,id}),
   data:async()=>{const [indexers,qualities]=await Promise.all([ask('indexer'),qualityRows(kind)]);return {rows,qualities,indexers:indexers.map(i=>[i.id,i.name])}}}
  const back=fn=>async()=>{await fn();$('back').onclick=()=>reload();$('back').hidden=false}
  const by=raw(select(rules.map(r=>[r.key,r.name]),choice.filter,v=>{choice.filter=v;keep();draw()})),find=el('input'),out=el('div')
  by.ariaLabel='Filter';find.type='search';find.placeholder=find.ariaLabel='Filter releases by title';find.value=words
  const list_=()=>{
   const terms=rules.find(r=>r.key===choice.filter).terms,some=sortReleases(rows.filter(x=>filterTitles([x.facts],terms).length&&x.title.toLowerCase().includes(words.trim().toLowerCase())),choice)
   out.replaceChildren()
   if(some.length)listTable({columns:releaseColumns[kind],choice,cells:releaseCells,rows:some,context:me,titled:'title',target:out,sorted:key=>{sortBy(releaseSort,key);list_()}})
   if(some.length<rows.length)out.append(el('p',(some.length?'Some':'All')+' results are hidden by the applied filter'))
  }
  find.oninput=()=>{words=find.value;list_()}
  body.replaceChildren(block('bar',find,by,button('Custom filters',back(()=>manageFilters(own)))),out);list_()
 }
 showResults=show;show(false)
 try{
  const [found,options,names]=await Promise.all([ask('release',want),api('list-options',{list}),kind==='series'?ask('indexerflag'):[]])
  known=options;flags=names;rows=found.map(x=>readRelease(x,kind,flags))
 }catch(e){failure='The search failed. '+e.message}
 if(body.isConnected)draw()
}
// Says what a release is before it is grabbed.
async function overrideRelease(x,me){
 const {kind}=me,tv=kind==='series',ask=(path,query)=>api('call',{kind,method:'GET',path,...query&&{query}})
 const [titles,qualities,languages,clients]=await Promise.all([api('library-titles'),qualityRows(kind),ask('language'),ask('downloadclient')])
 const fits=clients.filter(c=>c.enable&&c.protocol===x.protocol),r=x.quality?.revision||{},own=titles.filter(t=>t.kind===kind).map(t=>[t.id,t.title]).sort((a,b)=>a[1].localeCompare(b[1])),none=[['','Choose…']]
 const old={title:tv?x.mappedSeriesId:x.mappedMovieId,quality:x.quality?.quality.id,proper:Number(r.version>1),real:Number(r.real>0)},yes=[[0,'No'],[1,'Yes']]
 const f=form([['title',tv?'Series':'Movie',old.title??'',[...none,...own]],...tv?[['seasons','Season',[],{many:[]}],['episodes','Episodes',[],{many:[]}]]:[],
  ['quality','Quality',old.quality??'',[...none,...qualities]],['proper','Proper',old.proper,yes],['real','Real',old.real,yes],['languages','Languages',x.languages.map(l=>l.id),{many:languages.filter(l=>l.id>=0).map(l=>[l.id,l.name])}],
  ...fits.length>1?[['client','Download client','',[['','Default'],...fits.map(c=>[c.id,c.name])]]]:[]],'Grab Release',async d=>{
   if(!d.title)throw Error(tv?'Choose a series':'Choose a movie')
   if(tv&&!d.episodes)throw Error('Choose at least one episode')
   if(!d.quality)throw Error('Choose a quality')
   if(!d.languages)throw Error('Choose at least one language')
   const same=Number(d.quality)===old.quality&&Number(d.proper)===old.proper&&Number(d.real)===old.real,ids=text=>text.split(',').map(Number)
   const chosen={quality:same?x.quality:{quality:{id:Number(d.quality),name:qualities.find(q=>q[0]===Number(d.quality))[1]},revision:{version:d.proper==='1'?2:1,real:Number(d.real),isRepack:false}},
    languages:ids(d.languages).map(id=>languages.find(l=>l.id===id)),downloadClientId:Number(d.client)||null}
   await me.grab(x,tv?{override:{seriesId:Number(d.title),episodeIds:ids(d.episodes),...chosen}}:{movieId:Number(d.title),...chosen,shouldOverride:true})
   showResults()
  })
 raw(f.elements.title)
 if(tv){
  const {title,seasons,episodes}=f.elements;let all=[]
  const fill=(box,rows,on)=>{box.replaceChildren(...rows.map(([id,name])=>new Option(name,id,false,on.includes(id))));box.size=Math.min(8,Math.max(2,rows.length));box.disabled=!rows.length}
  const picked=box=>[...box.selectedOptions].map(o=>Number(o.value)),numbered=on=>fill(episodes,all.filter(e=>picked(seasons).includes(e.seasonNumber)).map(e=>[e.id,episodeNumber(e)+' - '+(e.title||'TBA')]),on)
  const load=async(numbers,on)=>{
   all=title.value?(await ask('episode','seriesId='+title.value)).sort((a,b)=>a.seasonNumber-b.seasonNumber||a.episodeNumber-b.episodeNumber):[]
   fill(seasons,[...new Set(all.map(e=>e.seasonNumber))].map(n=>[n,n?'Season '+n:'Specials']),numbers);numbered(on)
  }
  raw(episodes);title.onchange=()=>run(()=>load([],[]));seasons.onchange=()=>numbered([])
  const mapped=x.mappedEpisodeInfo||[];await load(mapped.map(e=>e.seasonNumber),mapped.map(e=>e.id))
 }
 aside(x,'Override and Grab',f)
}
// The same for a title of the library as its lists know it.
function searchTitle(i){return interactiveSearch(i.kind==='movie'?'movie':'series',i.kind==='movie'?{movieId:i.id}:{episodeId:i.id},i.title)}
