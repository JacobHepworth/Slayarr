// Add Movie and Add Series. Results appear while a person types. TMDB answers one request at a time, so only the
// newest term is looked up, and what a search leaves out is read for the cards in view while no search waits.
const monitorChoices=[
 ['all','All Episodes','Every episode except specials'],['future','Future Episodes','Episodes that have not aired yet'],['missing','Missing Episodes','Episodes without a file, and those still to air'],
 ['existing','Existing Episodes','Episodes that have a file'],['recent','Recent Episodes','Episodes of the past 90 days and those still to air'],['pilot','Pilot Episode','Only the first episode of the first season'],
 ['firstSeason','First Season','Every episode of the first season. All later ones are left out'],['lastSeason','Last Season','Every episode of the last season'],
 ['monitorSpecials','Monitor Specials','Specials, too. Other episodes stay as they are'],['unmonitorSpecials','Unmonitor Specials','No specials. Other episodes stay as they are'],['none','None','No episode']]
const addYes=[[1,'Yes'],[0,'No']]
const typeChoices=[['standard','Standard','Season and episode numbers (S01E05)'],['daily','Daily / Date','The date an episode aired (2020-05-25)'],['anime','Anime / Absolute','The number of an episode across all seasons (005)']]
const lookTitles=(kind,term)=>api('call',{kind,method:'GET',path:kind+'/lookup',query:String(new URLSearchParams({term}))})
const titleYear=(title,year)=>title+(year&&!title.includes(String(year))?' ('+year+')':'')
// Only TMDB's answer about one title has these.
const detailed=x=>!!(x.known||x.genres?.length||x.runtime)
const fetchDetails=async(kind,x)=>{const [more]=await lookTitles(kind,'tmdb:'+x.tmdbId);Object.assign(x,more,{known:true})}
// Reads what a list left out, one title at a time, for those whose `node` came into view. `known` says that nothing is
// missing, `wait` that something else goes first, and `done` draws the title again.
function inView(kind,{known,wait,done}){
 let waiting=[],reading=false;const titles=new Map()
 const watch=new IntersectionObserver(seen=>{
  for(const s of seen)if(s.isIntersecting){watch.unobserve(s.target);const x=titles.get(s.target);if(x&&!known(x))waiting.push([s.target,x])}
  read()
 })
 async function read(){
  if(reading)return
  reading=true
  try{while(waiting.length&&!wait()){const [node,x]=waiting.shift();if(!node.isConnected||known(x))continue;await fetchDetails(kind,x);done(x)}}catch{waiting=[]}finally{reading=false}
 }
 return {read,see(node,x){titles.set(node,x);watch.observe(node)},clear(){watch.disconnect();waiting=[];titles.clear()},hold(){waiting=[]}}
}
// The pages about a title at other sites.
function sitesOf(kind,x){
 const imdb=x.imdbId&&encodeURIComponent(x.imdbId),list=[]
 if(kind==='movie'){
  if(x.tmdbId)list.push(['TMDB','https://www.themoviedb.org/movie/'+x.tmdbId],['Letterboxd','https://letterboxd.com/tmdb/'+x.tmdbId])
  if(imdb)list.push(['IMDb','https://www.imdb.com/title/'+imdb+'/'],['Trakt','https://trakt.tv/movies/'+imdb],['Movie Chat','https://moviechat.org/'+imdb+'/'],['MDBList','https://mdblist.com/movie/'+imdb],['Blu-ray','https://www.blu-ray.com/search/?quicksearch=1&quicksearch_keyword='+imdb+'&section=theatrical'])
  if(x.wikidataId)list.push(['Wikidata','https://www.wikidata.org/wiki/'+encodeURIComponent(x.wikidataId)])
  if(x.youTubeTrailerId)list.push(['Trailer','https://www.youtube.com/watch?v='+encodeURIComponent(x.youTubeTrailerId)])
 }else{
  if(x.tmdbId)list.push(['TMDB','https://www.themoviedb.org/tv/'+x.tmdbId])
  if(x.tvdbId)list.push(['TheTVDB','https://www.thetvdb.com/?tab=series&id='+x.tvdbId])
  if(imdb)list.push(['IMDb','https://www.imdb.com/title/'+imdb+'/'],['Trakt','https://trakt.tv/shows/'+imdb],['MDBList','https://mdblist.com/show/'+imdb])
 }
 return list
}
function siteLinks(kind,x){
 return block('sites',...sitesOf(kind,x).map(([name,address])=>{const a=raw(el('a',name));a.href=address;a.target='_blank';a.rel='noopener noreferrer';return a}))
}
const posterOf=(kind,x)=>poster({kind,poster:x.remotePoster?'/'+x.remotePoster.split('/').pop():''})

// A text with tags, which offers the ones there are for the last of them.
function suggestTags(input,labels){
 const list=el('datalist');list.id='tags-'+ ++folderLists;input.setAttribute('list',list.id);input.autocomplete='off'
 const offer=()=>{
  const at=input.value.lastIndexOf(',')+1,head=at?input.value.slice(0,at)+' ':'',used=input.value.slice(0,at).toLowerCase().split(',').map(s=>s.trim())
  list.replaceChildren(...labels.filter(l=>!used.includes(l.toLowerCase())).map(l=>{const o=el('option');o.value=head+l;return o}))
 }
 input.addEventListener('focus',offer);input.addEventListener('input',offer);input.after(list)
}
// The numbers of tags that a person typed. New ones are created.
async function tagNumbers(kind,text){
 const known=await api('call',{kind,method:'GET',path:'tag'}),ids=[]
 for(const label of text.split(',').map(s=>s.trim()).filter(Boolean)){
  let tag=known.find(t=>t.label.toLowerCase()===label.toLowerCase())
  if(!tag)known.push(tag=await api('call',{kind,method:'POST',path:'tag',body:JSON.stringify({label})}))
  if(!ids.includes(tag.id))ids.push(tag.id)
 }
 return ids
}
// The folders that new titles can go to, and a way to register another.
async function rootChoices(kind){
 const roots=(await api('managed-roots',{kind})).filter(r=>r.accessible),first=roots.find(r=>r.id===1),home=first?.path||''
 // The way the page writes a folder that an API gives as a whole path.
 const short=path=>path===home?'media/'+(kind==='movie'?'Movies':'Series'):home&&path.startsWith(home+'/')?'media'+path.slice(home.length):path
 return Object.assign(roots.map(r=>[short(r.path),short(r.path)+(r.freeSpace?' • '+size(r.freeSpace)+' free':'')]),{short})
}
function newRoot(field,kind){
 let last=field.value
 field.add(new Option('Add a new path…','+'))
 field.addEventListener('change',e=>{
  if(field.value!=='+'){last=field.value;return}
  e.stopPropagation();field.value=last
  const path=prompt('Existing folder under media','media/')?.trim().replace(/\/+$/,'')
  if(path)run(async()=>{
   await api('register-root',{kind,path})
   field.add(new Option(path,path),field.options[field.options.length-1]);field.value=path;field.dispatchEvent(new Event('change',{bubbles:true}))
  })
 })
}

// The window that adds a title. `x` needs a TMDB ID, and `done` gets the title as it is in the library. The last
// choices are kept under `name`, unless `usual` gives the values to start with.
async function addTitle(kind,x,done=()=>{},{name='add-'+kind,usual}={}){
 const movie=kind==='movie',from=page
 if(x.folder===undefined){note('Loading…');await fetchDetails(kind,x);note()}
 const [roots,tags,languages]=await Promise.all([rootChoices(kind),api('call',{kind,method:'GET',path:'tag'}),movie?[]:api('call',{kind,method:'GET',path:'language'})]),places=movie?null:await api('request-defaults')
 if(from!==page)return
 const typed=lastChoices(name).tags??'',keys=['monitor','minimum','seasons','search','missing','cutoff',...movie?['root','target','tags']:[]]
 // Anime and other series each remember a folder, profile and tags of their own, so one never goes where the other does.
 const known=()=>x.seriesType&&x.seriesType!=='standard'?x.seriesType:'',lastType=lastChoices(name).type,store=type=>type==='anime'?name+'-anime':name
 const folderOf=type=>{const own=places[type==='anime'?type:'series'],path=own.roots.find(r=>r[0]===own.folder)?.[1];return path==='media'?'media/Series':path}
 const usualFor=type=>{
  const other=type==='anime'?'series':'anime',first=roots.some(r=>r[0]===folderOf(type))?folderOf(type):roots[0]?.[0]
  let folder=lastOf(store(type),'root',roots,first)
  // From before the two were told apart.
  if(type!=='anime'&&folder===folderOf(other)&&folderOf(other)!==folderOf(type))folder=first
  return {root:folder,target:lastOf(store(type),'target',qualities,type==='anime'?places.anime.profile:1080),tags:lastOf(store(type),'tags',null,'')}
 }
 const monitor=['monitor','Monitor',movie?'movieOnly':'all',movie?[['movieOnly','Movie Only'],['movieAndCollection','Movie and Collection'],['none','None']]:monitorChoices,false,{help:' '}]
 const profile=['target','Quality Profile',1080,qualities],root=['root','Root Folder',roots[0]?.[0],roots,true,{help:' '}],tagged=['tags','Tags, separated by commas',typed]
 const make=(fields,...more)=>usual?form(fields.map(v=>v[0] in usual?v.with(2,usual[v[0]]):v),...more):lastingForm(name,keys,fields,...more)
 const f=make(movie?[root,monitor,availability,profile,tagged,['search','Start search for missing movie',1,addYes]]
  :[root,tagged,monitor,['seasons','Season Folder',1,addYes],profile,['type','Series Type','standard',typeChoices,false,{help:' '}],
   ['language','Language',x.language?.id,languages.filter(l=>l.id>0).map(l=>[l.id,l.name]),false,{help:'For the names and summaries of the series and its episodes'}],
   ['missing','Start search for missing episodes',0,addYes],['cutoff','Start search for cutoff unmet episodes',0,addYes]],movie?'Add Movie':'Add',async d=>{
  const common={tmdbId:x.tmdbId,title:x.title,qualityProfileId:Number(d.target),rootFolderPath:d.root,tags:await tagNumbers(kind,d.tags)}
  const body=movie?{...common,monitored:d.monitor!=='none',minimumAvailability:d.minimum,addOptions:{monitor:d.monitor,searchForMovie:d.search==='1'}}
   :{...common,tvdbId:x.tvdbId||0,monitored:true,seasonFolder:d.seasons==='1',seriesType:d.type,language:{id:Number(d.language)},addOptions:{monitor:d.monitor,searchForMissingEpisodes:d.missing==='1',searchForCutoffUnmetEpisodes:d.cutoff==='1'}}
  const added=await api('call',{kind,method:'POST',path:kind,body:JSON.stringify(body)})
  $('modal').close();note('Added '+added.title);await done(added)
 })
 const fields=f.elements,help=n=>fields[n].parentNode.querySelector('small'),about=raw(el('p','','synopsis')),main=f.querySelector('.primary')
 // As upstream, a type that is known for the series comes before the last choice. Anime is always recognised, so it is never carried over.
 const touched=new Set(),settle=type=>{fields.type.value=type;for(const [k,v] of Object.entries(usualFor(type)))if(!touched.has(k))fields[k].value=v}
 if(!movie){
  settle(known()||(lastType==='daily'?lastType:'standard'))
  f.addEventListener('change',e=>{
   const key=e.target.name,type=fields.type.value
   if(!['root','target','tags','type'].includes(key))return
   touched.add(key);keepLast(store(type),{[key]:e.target.value});if(key==='type')settle(type)
  })
 }
 suggestTags(fields.tags,tags.map(t=>t.label));newRoot(fields.root,kind)
 const show=()=>{
  const spoken=list=>movie?undefined:list?.find(t=>String(t.language.id)===fields.language.value),other=spoken(x.translations)
  const title=other?.title||x.title,text=plain(other?.overview||x.overview)
  $('dialogTitle').textContent=titleYear(title,x.year);about.textContent=text;about.hidden=!text
  help('root').textContent='The folder “'+(spoken(x.folders)?.folder||x.folder||title)+'” is created automatically'
  if(!movie){
   main.textContent='Add '+title
   for(const [n,choices] of [['monitor',monitorChoices],['type',typeChoices]])help(n).textContent=choices.find(c=>c[0]===fields[n].value)?.[2]||''
  }else help('monitor').textContent=''
 }
 popup(titleYear(x.title,x.year),block('metainfo',posterOf(kind,x),block('rowtext',about,siteLinks(kind,x))),f)
 f.addEventListener('change',show);show()
 // The window is there at once. The names in other languages follow.
 if(!detailed(x))fetchDetails(kind,x).then(()=>{if(!f.isConnected)return;if(known()&&!touched.has('type'))settle(known());show()}).catch(()=>{})
}

let addTimer,addReader
async function addPage(gen){
 const movie=page==='Add Movie',kind=movie?'movie':'series',names=movie?'movie':'series'
 clearTimeout(addTimer);addReader?.clear()
 tool('Add','Add Manually',movie?()=>manual():season);tool('Import','Manual Import',()=>go('Manual Import'));tool('Settings','Metadata Settings',()=>go('Metadata Source'))
 const box=el('input'),count=el('small'),clear=button('Clear',()=>{box.value='';box.focus();return type()}),f=el('form','','bar addbar')
 box.type='search';box.placeholder=movie?'Name of a movie, tmdb:1234 or imdb:tt1234567':'Name of a series, tvdb:1234 or tmdb:1234';box.ariaLabel=movie?'Search for a movie':'Search for a series';box.autocomplete='off';box.value=q
 f.append(box,clear);$('panel').append(block('homeheading',el('h1',movie?'Add New Movie':'Add New Series')),f,count)
 let term=q.trim(),shown='',looking=false,rows=[],cards=new Map(),own=new Map(),any=true
 const hint='You can also enter an ID or the address of a page, such as '+(movie?'tmdb:1234 or imdb:tt1234567':'tvdb:1234 or tmdb:1234')+'.'
 const say=(title,text,action)=>{$('results').replaceChildren();count.textContent='';empty(title,text,action)}
 function facts(x){
  const all=[share(movie?x.ratings?.tmdb?.value:x.ratings?.value),x.originalLanguage?.name,x.genres?.join(', ')]
  if(movie)all.splice(0,0,x.certification,x.runtime?runtime(x.runtime):''),all.splice(4,0,x.studio)
  else{const n=x.statistics?.seasonCount;all.splice(1,0,detailed(x)?tr(releaseStates[x.status]||''):'',x.network);all.push(n?n===1?'1 Season':n+' Seasons':'')}
  return all.filter(Boolean).map(t=>raw(el('span',t)))
 }
 function draw(x){
  const id=own.get(x.tmdbId),open=()=>addTitle(kind,x,async()=>{await marks()}),text=titleYear(x.title,x.year)
  const name=raw(id?titleLink({kind,id},text):link(text,open));name.className='overviewname'
  const about=raw(el('div',plain(x.overview),'synopsis')),states=actions(...id?[badge('Already in your library','good')]:[],...x.isExcluded?[badge('On the import exclusion list','bad')]:[])
  const card=block('overviewrow',block('overviewposter',posterOf(kind,x)),block('overviewtext',block('overviewhead',name,states),about,block('overviewfacts',...facts(x)),siteLinks(kind,x)))
  card.onclick=e=>{if(!e.target.closest('a,button')&&!getSelection()?.toString())name.click()}
  return card
 }
 // Puts a new card in the place of one, with the picture that it already has.
 function again(x){
  const old=cards.get(x),card=draw(x),image=old.querySelector('img');if(!old.isConnected)return
  const fresh=card.querySelector('img');if(image?.src&&fresh){posterObserver.unobserve(fresh);fresh.replaceWith(image)}
  old.replaceWith(card);cards.set(x,card)
 }
 // Which titles the library has now.
 async function marks(){
  const mine=(await api('library-titles')).filter(t=>t.kind===kind);if(gen!==seq)return
  any=mine.length>0;own=new Map(mine.filter(t=>t.tmdb).map(t=>[t.tmdb,t.id]))
  if(cards.size)for(const x of rows)again(x);else if(!term)blank()
 }
 function blank(){
  rows=[];cards.clear()
  say('Enter the name of the '+names+' that you want to add',hint,any?undefined:button(movie?'Import Existing Movies':'Import Existing Series',()=>go('Library Import','',kind),'primary'))
 }
 // What the search left out, for the cards that came into view.
 const reader=addReader=inView(kind,{known:detailed,wait:()=>gen!==seq||looking||shown!==term,done:x=>{if(gen===seq)again(x)}})
 // One search at a time. While it runs, a newer term replaces the one that waits.
 async function look(){
  if(looking)return
  looking=true;reader.hold()
  try{
   while(gen===seq&&term&&shown!==term){
    const now=term;note('Searching…')
    let found,problem
    try{found=await lookTitles(kind,now)}catch(e){problem=e.message}
    if(gen!==seq)return
    shown=now;if(now!==term)continue
    note();reader.clear();cards.clear();rows=found||[]
    if(problem){say('Failed to load search results',problem,actions(button('Try again',()=>{shown='';return look()},'primary'),button('Settings',()=>go('Metadata Source'))));continue}
    if(!rows.length){say('Couldn\'t find any results for “'+now+'”',hint,actions(siteLink('Search TMDB','https://www.themoviedb.org/search/'+(movie?'movie':'tv')+'?query='),movie?siteLink('Search IMDb','https://www.imdb.com/find/?s=tt&q='):siteLink('Search TheTVDB','https://thetvdb.com/search?query='),button('Add Manually',movie?()=>manual():season)));continue}
    for(const x of rows)x.id?own.set(x.tmdbId,x.id):own.delete(x.tmdbId)
    count.textContent=rows.length===1?'1 Result':rows.length+' Results'
    const list=block('overviews medium found');for(const x of rows){const card=draw(x);cards.set(x,card);list.append(card);reader.see(card,x)}
    $('results').replaceChildren(list)
   }
  }finally{looking=false;if(gen===seq&&!term)note()}
  reader.read()
 }
 // The address follows what was typed, so that a link or the way back leads to the same results.
 function type(){
  clearTimeout(addTimer);term=q=box.value.trim();clear.hidden=!term
  history.replaceState(null,'','#'+encodeURIComponent(page)+(term?'?'+new URLSearchParams({q:term}):''));address=location.href
  if(!term){shown='';note();blank();return}
  addTimer=setTimeout(()=>{if(gen===seq)look()},300)
 }
 box.addEventListener('input',type);f.onsubmit=e=>{e.preventDefault();type();clearTimeout(addTimer);run(look)}
 clear.hidden=!term;box.focus()
 await marks();if(gen!==seq)return
 redraw=marks
 if(term)await look()
}
