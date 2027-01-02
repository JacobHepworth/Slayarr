// Manual Import, for files of downloads and the library, and Library Import, for whole folders.
const asPath=text=>{const n=el('span',text);n.dataset.raw='';return n}
const codeOf=title=>title.match(/S\d+(?:E\d+)+$/i)?.[0].toUpperCase()||''
const seriesOf=title=>codeOf(title)?title.slice(0,-codeOf(title).length).trim():''
const SEASONS=/^(?:(?:season|series|staffel|saison|temporada|s)[ ._-]*\d+|\d{1,2}|specials?)$/i
const upOf=dir=>dir.slice(0,Math.max(0,dir.lastIndexOf('/')))
let everyFolder=false
// Long lists come in parts, and what TMDB answered is kept while the page is open, so nothing is asked twice.
const PART=50,answers=new Map()
let startNow=false,listed='',listSkip=0
const partOf=place=>{if(listed!==place){listed=place;listSkip=0}return listSkip}
function partControls(shown,total){
 if(total<=PART)return
 const move=n=>()=>{listSkip=Math.max(0,n);return render()}
 if(listSkip)$('paging').append(button('Previous',move(listSkip-PART)))
 $('paging').append(el('small',(listSkip+1)+'–'+(listSkip+shown)+' / '+total))
 if(listSkip+shown<total)$('paging').append(button('Next',move(listSkip+PART)))
}
const importWays=base=>[['mode','Import method',base==='media'?'move':'link',base==='media'?[['move','Move to the folder of the title'],['link','Hard link'],['copy','Independent copy']]:[['link','Hard link'],['copy','Independent copy'],['move','Move to the folder of the title']]],['extras','Related files','0',[['0','Video only'],['1','Include matching subtitles, artwork and metadata']]]]
const importNote=base=>base==='media'?'Files that are already in the folder of their title stay there.':'The original file stays where it is unless you move it.'
const inFolder=path=>/^(?:\/|(?:media|inbox)(?:\/|$))/.test(path),folderName=text=>text.trim().replace(/^\/app\//,'').replace(/\/+$/,'')
// The window of Manual Import: first a folder, then what to do with it.
function manualImport(folder=''){
 const f=form([['folder','Folder',folder,'folder',false,{browse:'anywhere'}]],'Interactive Import',()=>importFolder(chosen())),field=f.elements.folder
 const chosen=()=>{const path=folderName(field.value);if(!path)throw Error('Choose a folder');usedFolder(path);return path}
 // Both apps look through the folder and take what each is sure of.
 const quick=button('Move Automatically',async()=>{
  const path=chosen(),failed=[];await finished('Importing…')
  for(const kind of ['movie','series'])try{await runTask(kind,{name:kind==='movie'?'DownloadedMoviesScan':'DownloadedEpisodesScan',path})}catch(e){failed.push(e.message)}
  await render();if(failed.length>1)throw Error([...new Set(failed)].join('. '));note('Imported what could be identified')
 })
 f.lastChild.prepend(quick,button('Auto Import',()=>{const path=chosen();startNow=true;return go('Library Import',path,'auto')}))
 const help=el('ul');help.append(...['Interactive Import lists the files, and you say what each one is.','Move Automatically imports what can be identified for certain.','Auto Import finds the closest movie or series for every new file, and adds those you do not have.'].map(text=>el('li',text)))
 popup('Manual Import - Select Folder',el('p','Choose the folder with the files that you want to import.'),f,help,keptFolders(path=>{field.value=path;field.focus()}),
  el('h3','Downloads'),actions(button('Import Finished Downloads',()=>change('automatic')),button('Locate Remote File',()=>locateRemote())))
}
// The files of a folder, in the same window.
async function importFolder(folder){
 const list=fileChooser('',{query:{folder},modes:true,filters:true,done:finished})
 popup('Manual Import - '+folder,list.body);widen();$('back').onclick=()=>manualImport(folder);$('back').hidden=false
 await list.load()
}
// Auto Import: the new files of a folder, each with its closest title.
async function autoFolder(gen){
 const folder=inFolder(q.replace(/^\/app\//,''))?folderName(q):'',base=/^media(\/|$)/.test(folder)?'media':''
 const [found,...roots]=await Promise.all([api('importable',folder?{folder,auto:1}:{downloadId:q}),api('managed-roots',{kind:'movie'}),api('managed-roots',{kind:'series'})]);if(gen!==seq)return
 const rows=found.filter(r=>!r.done)
 if(rows.length)return autoImport(gen,{rows,base,folder:folder||q,tops:new Set([folder,'inbox','media','media/Movies','media/Series',...roots.flat().map(r=>r.path.replace(/^.*?(?=media(?:\/|$))/,''))])})
 tool('Back','Library Import',()=>go('Library Import'))
 return empty('No new files',base?'Inside media, only the folders of your movies and series are searched. Choose the folder in Library Import to include it.':'Every video in this folder is imported already, or there is none.',button('Choose another folder',()=>manualImport(folder),'primary'))
}

const seriesMonitor=[['all','All episodes'],['future','Future episodes'],['missing','Missing episodes'],['existing','Episodes with files'],['recent','Past 90 days and future'],['pilot','Pilot only'],['firstSeason','First season'],['lastSeason','Latest season'],['none','No episodes']]
async function libraryImport(gen){
 if(asked==='auto'&&q)return autoFolder(gen)
 const kind=asked==='series'?'series':'movie',tv=kind==='series'
 const tabs=block('tabs')
 for(const [k,label] of [['movie','Movies'],['series','Series']])tabs.append(button(tr(label),()=>go('Library Import','',k),k===kind?'selected':''))
 $('panel').append(block('homeheading',el('h1',tr('Library Import')),tabs))
 tool('Refresh','Refresh',render)
 if(!q){
  $('panel').append(el('p','Add the films and series that you already have. Choose the folder that contains a folder for each title. Files stay where they are.'),actions(button('Import downloads or single files',()=>manualImport())))
  const {roots}=await api('library-import',{kind});if(gen!==seq)return
  table(['Folder','Folders to import','Actions'],roots,r=>[asPath(r.path),r.folders,r.folders||r.added?button('Choose',()=>go('Library Import',r.path,kind),r.folders?'primary':''):badge('Nothing to import','good')])
  if(!roots.length)$('results').append(el('p','No folder chosen yet.'))
  const open=path=>go('Library Import',path,kind)
  $('results').append(actions(button('Choose another folder',()=>chooseFolder(tv?'Choose a folder for series':'Choose a folder for movies',path=>roots.some(r=>r.path===path)?null:api('register-root',{kind,path}),{then:open}),roots.length?'':'primary')))
  return
 }
 tool('Back','All folders',()=>go('Library Import','',kind))
 const skip=partOf(kind+' '+q),{folders,total,hidden}=await api('library-import',{kind,root:q,skip,added:everyFolder?1:0});if(gen!==seq)return
 // The last part is gone once everything in it is imported.
 if(!folders.length&&skip){listSkip=Math.max(0,skip-PART);return render()}
 $('panel').append(asPath(q),block('bar',select([['','New titles only'],['1','All folders']],everyFolder?'1':'',v=>{everyFolder=!!v;listSkip=0;return render()})))
 if(!folders.length)return empty('Nothing to import','Every folder here belongs to a title of your library.')
 const yes=[['1','Yes'],['0','No']]
 // Each setting has a choice for all folders above the list, and one in each row.
 const settings=[['monitor','Monitor',tv?seriesMonitor:[['movie','Yes'],['none','No']],tv?'all':'movie'],['target','Quality profile',qualities,1080],...(tv?[['type','Series type',[['','Detect'],['standard','Standard'],['daily','Daily'],['anime','Anime']],''],['seasons','Season folders',yes,'1']]:[['minimum','Minimum availability',availability[3],'released']]),['tags','Tags, separated by commas',null,'']]
 const labels=(await api('tags')).map(t=>t.title);if(gen!==seq)return
 const line=f=>({f,kind,names:[f.name]})
 return matchList(gen,{
  lines:folders.map(line),settings,labels,lasting:key=>!['type','tags'].includes(key)&&'add-'+kind,noun:'folder',total,hidden,
  // Read before anything is imported, because imported folders leave the list and move the others up.
  async all(){
   const found=[]
   for(;;){const d=await api('library-import',{kind,root:q,skip:found.length});found.push(...d.folders);if(!d.folders.length||found.length>=d.total||gen!==seq)return found.map(line)}
  },
  send:x=>api('import-folder',{kind,path:x.f.path,id:x.id,...x.values()}),
  async finish(done){
   const left=[]
   for(const x of done){const rows=(await api('importable',{folder:x.f.path})).filter(r=>!r.done);if(rows.length)left.push([x.f.name,rows.length===1?'1 file':rows.length+' files',button('Manual Import',()=>importFolder(folderName(x.f.path)))])}
   return left
  }
 })
}
// Import everything certain
// Goes through all lines, one after another. check answers whether a line can be imported: yes, no (a person has
// to look at it) or null (the library has it). When TMDB has to wait, so does this, for as long as it says.
async function importCertain(lines,{check,send,going,pause,progress}){
 const done=[],failed=[],unsure=[];let seen=0,bad=0
 const patient=async fn=>{for(;;)try{return await fn()}catch(e){
  const wait=Number(e.message.match(/(\d+) (?:more )?seconds/)?.[1])
  if(!wait||!going())throw e
  await pause(wait);if(!going())throw e
 }}
 for(const x of lines){
  if(!going())break
  progress(seen,lines.length,done.length)
  try{
   const yes=await patient(()=>check(x))
   if(yes&&!going())break
   if(yes){
    const r=await patient(()=>send(x))
    if(r?.notes?.length)failed.push([x,r.notes.join('. ')])
    if(!r?.notes||r.imported)done.push(x)
   }else if(yes===false)unsure.push(x)
   bad=0;seen++
  }catch(e){
   failed.push([x,e.message]);seen++
   // Something is wrong with more than this one line.
   if(++bad===3)break
  }
 }
 return {done,failed,unsure,rest:lines.length-seen}
}
// End of import everything certain
// A list in which each folder or file gets the closest title of TMDB. A person confirms what is not certain.
// existing: whether titles that are in the library can be chosen, too.
// A setting without options is a text for the whole list, with `labels` as suggestions.
// lasting: under which name the browser remembers a setting, if it does.
async function matchList(gen,{lines,settings=[],labels=[],lasting=()=>'',noun,send,finish,existing,total,all,hidden=0}){
 settings=settings.map(([key,label,options,value])=>[key,label,options,lasting(key)?lastOf(lasting(key),key,options,value):value])
 const rowSettings=existing?[]:settings.filter(s=>s[2]),several=noun+'s'
 lines=lines.map(x=>{
  const check=el('input');check.type='checkbox';check.disabled=true;check.ariaLabel=x.f.name
  const own=Object.fromEntries(rowSettings.map(([key,label,options,value])=>{const s=select(options,value);s.ariaLabel=label;return [key,s]}))
  return {...x,check,own,match:block('matchcell'),results:[],id:0,state:'',asked:false,values:()=>Object.fromEntries(Object.entries({...shared,...own}).map(([k,s])=>[k,s.value]))}
 })
 const shared={},defaults=el('div','','fields inline')
 for(const [key,label,options,value] of settings){const l=el('label',label);if(!options){const x=shared[key]=el('input');x.name=key;x.value=value;l.append(x);suggestTags(x,labels);defaults.append(l);continue}
  shared[key]=select(options,value,v=>{if(lasting(key))keepLast(lasting(key),{[key]:v});for(const x of lines)if(x.own[key])x.own[key].value=v});l.append(shared[key]);defaults.append(l)}
 // busy: everything certain is being imported, on all pages. progress is what it says meanwhile.
 let running=false,round=0,busy=false,progress=''
 const place=x=>x.kind+' '+x.f.path
 const start=button('Import',()=>importAll(),'primary'),count=el('small',''),look=el('button','Auto Import','primary')
 // Not a usual button, because it has to stay usable to stop what it started.
 look.type='button';look.onclick=()=>run(async()=>{if(running)running=false;else if(!busy)await lookUp();tally()})
 const certain=button('Import everything certain',()=>everything()),away=el('small','')
 const tally=()=>{const n=lines.filter(x=>x.check.checked).length;start.textContent=n===1?'Import 1 '+noun:'Import '+n+' '+several;start.disabled=!n;
  const open=lines.filter(x=>!x.asked).length
  start.hidden=busy||!lines.some(x=>x.asked);certain.hidden=running||busy;look.hidden=!running&&(busy||!open);look.textContent=running?'Stop':'Auto Import';look.className=running||n?'':'primary'
  const gone=hidden+lines.filter(x=>x.row?.hidden).length;away.textContent=gone?'Hidden because already in the library: '+gone:''
  count.textContent=busy?progress:running?'Finding matches: '+(lines.length-open)+' / '+lines.length:open===lines.length?'Matches this list with TMDB. Nothing is looked up before that.':''}
 // Only the first of several that mean the same title can be imported. Episodes may come from many folders.
 const settle=()=>{
  const used=new Set()
  for(const x of lines){
   const tv=x.kind==='series',r=x.results.find(r=>r.id===x.id),key=x.kind+x.id,twin=r&&used.has(key)&&!(existing&&tv)
   if(r&&x.check.checked&&!twin)used.add(key)
   const closed=!r||r.library&&!existing
   x.check.disabled=closed
   // Only what is certainly in the library is put away. A wrong guess has to stay in sight.
   if(x.row)x.row.hidden=!existing&&!everyFolder&&x.known&&!!r?.library
   if(closed||twin)x.check.checked=false
   const nodes=[]
   if(x.results.length){const s=select(x.results.map(r=>[r.id,tv&&r.air?r.title+' ('+r.air.slice(0,4)+')':r.title]),x.id,v=>{x.id=Number(v);x.sure=true;x.check.checked=!x.results.find(r=>r.id===x.id).held;settle()});s.ariaLabel='Match';s.dataset.raw='';nodes.push(s)}
   if(!x.asked&&!x.state)nodes.push(x.f.added?badge('Already in the library','blue'):badge('Not looked up'))
   else if(x.state==='failed')nodes.push(badge(x.error,'bad'))
   else if(!r)nodes.push(badge('No match','bad'))
   else if(r.library&&!existing)nodes.push(badge('Already in the library','blue'))
   else if(twin)nodes.push(badge(existing?'Same title as another file':'Same title as another folder','bad'))
   else{
    if(!x.sure)nodes.push(badge('Check this match','blue'))
    if(r.held)nodes.push(badge(x.check.checked?'Replaces the file it has':'Already has a file','blue'))
    else if(existing&&!r.library)nodes.push(badge('New title','good'))
   }
   nodes.push(button('Search',()=>find(x)))
   x.match.replaceChildren(...nodes)
  }
  tally()
 }
 const take=(x,v)=>{const r=v.results[v.pick];x.state='';x.asked=true;answers.set(place(x),v);x.results=v.results;x.sure=v.sure;x.known=v.sure;x.id=r?r.id:0;x.check.checked=!!r&&v.sure&&x.f.files>0&&!r.held}
 // The first name that leaves no doubt decides. Otherwise the first one that finds something does.
 async function closest(x){
  let first
  for(const name of x.names){const v=await api('match-folder',{kind:x.kind,name});if(v.sure)return v;if(!first?.results.length)first=v}
  return first
 }
 function find(x){
  popup('Find a match',asPath(x.f.path),form([['name','Title, or an ID such as tmdb:1234',x.names[0],'text',true]],'Search',async d=>{
   const id=d.name.match(/^\s*(tmdb|imdb|tvdb):\s*(\w+)\s*$/i),v=await api('match-folder',{kind:x.kind,name:id?'{'+id[1]+'-'+id[2]+'}':d.name})
   if(!v.results.length)throw Error('No matches found.')
   answers.delete(place(x));take(x,v);x.known=false;x.check.checked=v.sure&&!v.results[v.pick].held;settle();$('modal').close()
  }))
 }
 async function importAll(){
  const chosen=lines.filter(x=>x.check.checked),done=[],failed=[]
  running=false
  for(const [n,x] of chosen.entries()){
   note('Importing '+(n+1)+' of '+chosen.length+' '+several+'…')
   try{
    const r=await send(x)
    if(r?.notes?.length)failed.push([x,r.notes.join('. ')])
    if(!r?.notes||r.imported)done.push(x)
   }catch(e){failed.push([x,e.message])}
  }
  await conclude(chosen.length,done,failed)
 }
 async function conclude(count,done,failed,more=[]){
  if(gen===seq)note('Scanning media…')
  // Which titles are in the library has changed for these.
  for(const [key,v] of answers)if(done.some(x=>key.startsWith(x.kind+' ')&&v.results.some(r=>r.id===x.id)))answers.delete(key)
  if(done.length)try{await api('scan')}catch(e){failed.push([{f:{name:'Scan Media'}},e.message])}
  const left=finish?await finish(done):[]
  if(gen!==seq)return
  startNow=false;await render()
  popup(existing?'Auto Import':'Library Import',el('p','Imported '+done.length+' of '+count+' '+several),...more,
   ...(failed.length?[el('h3','Not imported'),...failed.map(([x,why])=>block('dashrow',block('rowtext',asPath(x.f.name),el('small',why))))]:[]),
   ...(left.length?[el('h3','Files without a match'),...left.map(([name,text,more])=>block('dashrow',block('rowtext',asPath(name),el('small',text)),more))]:[]),
   actions(button('Open library',()=>openLibrary(new Set(done.map(x=>x.kind)).size===1?done[0].kind:''),'primary')))
 }
 // Every page, not only this one. What a person chose on this page counts.
 async function everything(){
  const own=++round,going=()=>running&&own===round&&gen===seq,used=new Set(),here=new Map(lines.map(x=>[place(x),x]))
  const tell=text=>{progress=text;if(gen===seq)tally()}
  let result
  running=busy=true;$('paging').hidden=true;tell('Reading folders…')
  try{
   const list=(await all()).map(x=>here.get(place(x))||{...x,values:()=>Object.fromEntries(Object.entries(shared).map(([k,s])=>[k,s.value]))})
   result=await importCertain(list,{
    going,progress:(n,of,done)=>tell('Checked '+n+' of '+of+', imported '+done),
    async check(x){
     const v=x.check&&x.asked?null:answers.get(place(x))||await closest(x)
     if(x.check){if(v){take(x,v);settle()}}
     else{answers.set(place(x),v);x.results=v.results;x.sure=x.known=v.sure;x.id=v.results[v.pick]?.id||0}
     const r=x.results.find(r=>r.id===x.id),several=existing&&x.kind==='series'
     if(r?.library&&!existing&&x.sure)return null
     if(!r||used.has(x.kind+x.id)&&!several)return false
     return x.check?x.check.checked:x.sure&&x.f.files>0&&!r.held&&(existing||!r.library)
    },
    async send(x){const r=await send(x);used.add(x.kind+x.id);return r},
    async pause(seconds){
     const until=Date.now()+(seconds+1)*1000
     tell('TMDB has to wait. Continues at '+formatDate(new Date(until),prefs.look.timeFormat)+'.')
     while(going()&&Date.now()<until)await new Promise(r=>setTimeout(r,500))
    }
   })
  }finally{running=busy=false;$('paging').hidden=false;if(gen===seq)tally()}
  const {done,failed,unsure,rest}=result
  await conclude(done.length+failed.filter(([x])=>!done.includes(x)).length,done,failed,[
   ...(unsure.length?[el('p','Left for you to check: '+unsure.length)]:[]),...(rest?[el('p','Not reached: '+rest)]:[])])
 }
 const master=el('input');master.type='checkbox';master.ariaLabel='Select page'
 // Nothing is replaced because of this one: that takes a tick of its own.
 master.onchange=()=>{for(const x of lines)if(!x.check.disabled)x.check.checked=master.checked&&!x.results.find(r=>r.id===x.id)?.held;settle()}
 for(const x of lines)x.check.onchange=settle
 $('panel').append(defaults,block('bar',look,start,certain,count),el('p','Import everything certain goes through all pages and leaves out what it is unsure of. Keep this page open until it is done.'),away)
 table([master,existing?'File or folder':'Folder',...existing?['Type']:[],'Match',...rowSettings.map(s=>s[1])],lines,x=>[x.check,block('rowtext',asPath(x.f.name),el('small',x.f.files===1?'1 file':x.f.files+' files')),...existing?[x.kind==='series'?'Series':'Movie']:[],x.match,...rowSettings.map(s=>x.own[s[0]])])
 for(const x of lines)x.row=x.check.closest('tr')
 for(const x of lines)if(answers.has(place(x)))take(x,answers.get(place(x)))
 settle();partControls(lines.length,total)
 // One after another, at the pace TMDB allows, and only when a person asked for it.
 async function lookUp(){
  const own=++round;let failed=0;running=true
  for(const x of lines){
   if(!running||own!==round||gen!==seq)return
   if(x.asked)continue
   x.state='';tally()
   try{const v=await closest(x);if(gen!==seq)return;failed=0;if(!x.asked)take(x,v)}
   catch(e){
    if(gen!==seq)return
    x.state='failed';x.error=e.message
    // TMDB may be out of reach, or the requests of this hour used up. More of them would not help.
    if(++failed===2){note(e.message,true);break}
   }
   settle()
  }
  running=false;settle()
 }
 if(startNow){startNow=false;run(lookUp)}
}
// Every new file with the closest movie or series, which is added when the library does not have it.
async function autoImport(gen,{rows,base,folder,tops}){
 const plain=s=>s.toLowerCase().replace(/[^\p{L}\p{N}]/gu,''),units=new Map(),dirs=new Map()
 for(const i of rows){
  let dir=upOf(i.file[0]==='/'?i.file:(base||'inbox')+'/'+i.file)
  if(!tops.has(dir)&&SEASONS.test(dir.split('/').pop())&&!tops.has(upOf(dir)))dir=upOf(dir)
  const name=seriesOf(i.title),key=codeOf(i.title)?'series '+(plain(name)||dir):'movie '+i.file
  if(!units.has(key))units.set(key,{kind:codeOf(i.title)?'series':'movie',items:[],dirs:new Set(),names:new Set([name||i.title])})
  const u=units.get(key);u.items.push(i);u.dirs.add(dir)
  if(!tops.has(dir))u.names.add(dir.split('/').pop())
  dirs.set(dir,(dirs.get(dir)||new Set()).add(key))
 }
 const lines=[...units.values()].map(u=>{
  const [dir]=u.dirs,one=u.items[0]
  // A folder in the library that holds this title alone becomes its folder. Other files move to a new one.
  const keep=base==='media'&&u.dirs.size===1&&!tops.has(dir)&&tops.has(upOf(dir))&&dirs.get(dir).size===1
  const path=u.items.length===1?one.file:u.dirs.size===1?dir:[...u.names][0]
  return {kind:u.kind,names:[...u.names].slice(0,2),keep:keep?dir:'',items:u.items,f:{name:path.split('/').pop()||path,path,files:u.items.length}}
 }).sort((a,b)=>a.f.path.localeCompare(b.f.path))
 $('panel').append(el('p','Each file is matched with the closest movie or series. Certain matches are selected. Check the others, or search again.'),asPath(folder),el('p',importNote(base)))
 tool('Back','Manual Import',()=>manualImport(folder))
 const skip=partOf('auto '+folder),shown=lines.slice(skip,skip+PART)
 if(!shown.length&&skip){listSkip=Math.max(0,skip-PART);return render()}
 return matchList(gen,{
  lines:shown,total:lines.length,all:()=>lines,noun:'title',existing:true,lasting:key=>key==='mode'&&'import-'+base,settings:[['target','Quality profile',qualities,1080],...importWays(base).map(([key,label,value,options])=>[key,label,options,value])],
  send:x=>api('auto-import',{kind:x.kind,id:x.id,base,path:x.keep,...x.values(),replace:x.results.find(r=>r.id===x.id).held?1:0,files:JSON.stringify(x.items.map(i=>({file:i.file,code:codeOf(i.title)})))})
 })
}
