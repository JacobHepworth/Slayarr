// The list in which files get their title, quality and languages, as in Interactive Import of the originals. Manage
// Files, Manage Episodes, Manual Import and the queue all use it.
const releaseTypeChoices=[['unknown','Unknown'],['singleEpisode','Single Episode'],['multiEpisode','Multi-Episode'],['seasonPack','Season Pack'],['multiSeasonPack','Multi-Season Pack']]
const chooserNames={kind:'Type',title:'Title',relativePath:'Relative Path',movie:'Movie',series:'Series',season:'Season',episodes:'Episodes',releaseGroup:'Release Group',quality:'Quality',languages:'Languages',size:'Size',releaseType:'Release Type',customFormats:'Custom Formats',indexerFlags:'Indexer Flags',rejections:'Rejections'}
const chooserSorts='relativePath kind title movie series quality languages size releaseType customFormats indexerFlags rejections'
const chooserColumns={'':columnsOf(chooserNames,chooserSorts,'relativePath kind title season episodes releaseGroup quality languages size releaseType customFormats indexerFlags rejections',''),movie:columnsOf(chooserNames,chooserSorts,'relativePath movie releaseGroup quality languages size customFormats indexerFlags rejections',''),series:columnsOf(chooserNames,chooserSorts,'relativePath series season episodes releaseGroup quality languages size releaseType customFormats indexerFlags rejections','')}
const chooserOrder={relativePath:x=>(x.relativePath||x.path||'').toLowerCase(),kind:x=>x.kind,title:x=>(x[x.kind]?.title||'').toLowerCase(),movie:x=>(x.movie?.title||'').toLowerCase(),series:x=>(x.series?.title||'').toLowerCase(),quality:x=>x.qualityWeight||0,languages:x=>(x.languages||[]).map(l=>l.name).join(),size:x=>x.size||0,releaseType:x=>x.releaseType||'',customFormats:x=>x.customFormatScore||0,indexerFlags:x=>x.indexerFlags||0,rejections:x=>x.rejections?.length||0}
// A list of buttons to choose one of, with a search among many.
function chooseOne(title,choices,pick){
 const list=block('choicelist'),find=el('input');find.type='search';find.placeholder=find.ariaLabel='Search'
 const draw=()=>{
  const words=find.value.trim().toLowerCase(),some=choices.filter(c=>c[1].toLowerCase().includes(words))
  list.replaceChildren(...some.slice(0,200).map(([v,name])=>raw(button(name,()=>pick(v),'choice'))),some.length?some.length>200?el('p','Type more to see the others'):'':el('p','No matches'))
 }
 find.oninput=draw;draw();return over(title,...choices.length>12?[find]:[],list)
}
// Without a kind, films and series are in one list, and each file has a type of its own.
// `query` says which files the server lists. With `fixed`, they stay with their title. `removes` offers to delete them,
// `modes` asks how to import, and `filters` can hide the files that are in the library. `done` follows an import.
function fileChooser(kind,{query,fixed=false,removes=false,modes=false,filters=false,done,label='Import'}){
 const isFilm=x=>x.kind==='movie',idOf=x=>x[isFilm(x)?'movieFileId':'episodeFileId'],titleKey=kind||'title',all=chooserColumns[kind],picks=makePicks(new Set(),x=>x.id),body=block('chooser')
 const choice={sort:'relativePath',down:false,arranged:[]};let rows,original=new Map(),failure='',mode='',unmapped=filters,busy='';const lists={}
 const chosen=()=>(rows||[]).filter(picks.has),episodeList=new Map()
 const options=async of=>lists[of]||=await fileChoices(of)
 const oneKind=list=>{const [{kind:of}]=list;if(list.some(x=>x.kind!==of))throw Error('Choose files of one type first');return of}
 const episodesFor=async id=>{if(!episodeList.has(id))episodeList.set(id,(await callApp('series','GET','episode',{query:{seriesId:id}})).sort((a,b)=>a.seasonNumber-b.seasonNumber||a.episodeNumber-b.episodeNumber));return episodeList.get(id)}
 const missing=x=>[!x[x.kind]&&titleKey,...isFilm(x)?[]:[x.seasonNumber==null&&'season',!x.episodes?.length&&'episodes'],!x.quality&&'quality',!x.languages?.length&&'languages'].filter(Boolean)
 const wanted={title:'a title',movie:'a movie',series:'a series',season:'a season',episodes:'at least one episode',quality:'a quality',languages:'at least one language'}
 // The server looks again at files whose details changed: their formats, score and what speaks against them.
 async function again(list){
  busy='Checking…';draw()
  try{
   for(const of of ['movie','series'])for(let mine=list.filter(x=>x.kind===of&&x[of]),film=of==='movie';mine.length;mine=mine.slice(1000)){
    const part=mine.slice(0,1000)
    const got=await callApp(of,'POST','manualimport',{body:part.map(x=>({id:x.id,path:x.path,...film?{movieId:x.movie.id}:{seriesId:x.series.id,seasonNumber:x.seasonNumber,episodeIds:(x.episodes||[]).map(e=>e.id),releaseType:x.releaseType},quality:x.quality,languages:x.languages,releaseGroup:x.releaseGroup,indexerFlags:x.indexerFlags,downloadId:x.downloadId}))})
    for(const now of got){const x=rows.find(x=>x.id===now.id);if(x)for(const key of ['customFormats','customFormatScore','rejections',...film?[]:['seasonNumber','episodes']])if(now[key]!==undefined&&(key!=='episodes'||now.episodes.length))x[key]=now[key]}
   }
  }finally{busy='';draw()}
 }
 async function set(list,change){for(const x of list){Object.assign(x,typeof change==='function'?change(x):change);picks.ids.add(x.id)}await again(list)}
 const count=list=>list.length===1?list[0].relativePath||list[0].path:list.length+' files'
 const alter={
  // The other app reads the file afresh. What it finds takes the place of what this one said.
  async kind(list){
   const back=over('Select Type - '+count(list),form([['kind','Type',list[0].kind,[['movie','Movie'],['series','Series']]]],'Select Type',async d=>{
    back();const some=list.filter(x=>x.kind!==d.kind);if(!some.length)return
    busy='Checking…';draw()
    try{
     for(let n=0;n<some.length;n+=1000){
      const got=await callApp(d.kind,'POST','manualimport',{body:some.slice(n,n+1000).map(x=>({id:x.id,path:x.path,downloadId:x.downloadId}))})
      for(const now of got){const at=rows.findIndex(x=>x.id===now.id);if(at>=0){rows[at]={...now,relativePath:rows[at].relativePath,kind:d.kind};picks.ids.add(now.id)}}
     }
    }finally{busy='';draw()}
   }))
  },
  async [titleKey](list){
   const kind=oneKind(list),film=kind==='movie'
   const titles=(await api('library-titles')).filter(t=>t.kind===kind).map(t=>[t.id,t.title]).sort((a,b)=>a[1].localeCompare(b[1]))
   const back=chooseOne((film?'Select Movie - ':'Select Series - ')+count(list),titles,async id=>{const title={id,title:titles.find(t=>t[0]===id)[1]};back();await set(list,film?{movie:title}:{series:title,seasonNumber:undefined,episodes:[]})})
  },
  async season(list){
   const ids=[...new Set(list.map(x=>x.series?.id))];if(ids.length!==1||!ids[0])throw Error('Choose one series for these files first')
   const seasons=[...new Set((await episodesFor(ids[0])).map(e=>e.seasonNumber))].reverse()
   const back=chooseOne('Select Season - '+count(list),seasons.map(n=>[n,n?'Season '+n:'Specials']),async n=>{back();await set(list,{seasonNumber:n,episodes:[]})})
  },
  async episodes(list){
   const [first]=list;if(!first.series||first.seasonNumber==null||list.some(x=>x.series?.id!==first.series.id||x.seasonNumber!==first.seasonNumber))throw Error('Choose one series and season for these files first')
   const some=(await episodesFor(first.series.id)).filter(e=>e.seasonNumber===first.seasonNumber),marks=makePicks(new Set(list.flatMap(x=>(x.episodes||[]).map(e=>e.id))),e=>e.id),find=el('input'),out=el('div'),state={sort:'number',down:false,arranged:[['number',true],['title',true],['airDate',true]]}
   find.type='search';find.placeholder=find.ariaLabel='Filter episodes by title or number'
   const save=button('Select Episodes',async()=>{
    const picked=some.filter(marks.has),each=picked.length/list.length
    // Several files get their episodes in the order of the list.
    back();await set(list,x=>({episodes:picked.slice(list.indexOf(x)*each,(list.indexOf(x)+1)*each)}))
   },'primary')
   marks.changed=()=>{const n=some.filter(marks.has).length,off=!n||n%list.length>0;save.disabled=off;setTimeout(()=>{save.disabled=off})}
   const show=()=>{
    const words=find.value.trim().toLowerCase(),seen=some.filter(e=>(e.title||'').toLowerCase().includes(words)||e.episodeNumber===Number(words||-1))
    out.replaceChildren();if(!some.length)return out.append(el('p','No episodes were found for the selected season'))
    listTable({columns:[column('number','#',true),column('title','Title',true),column('airDate','Air Date',true)],choice:state,rows:sortTitles_(seen,state),picks:marks,titled:'title',target:out,sorted:key=>{sortBy(state,key);show()},
     cells:{number:[e=>e.episodeNumber+(e.absoluteEpisodeNumber&&e.absoluteEpisodeNumber!==e.episodeNumber?' ('+e.absoluteEpisodeNumber+')':'')],title:[e=>e.title||'TBA',true],airDate:[e=>e.airDate?day(e.airDate):'']}})
   }
   const sortTitles_=(seen,{sort,down})=>{const by={number:e=>e.episodeNumber,title:e=>e.title||'',airDate:e=>e.airDate||''}[sort];return seen.toSorted((a,b)=>(by(a)<by(b)?-1:by(a)>by(b)?1:0)*(down?-1:1))}
   find.oninput=show
   const back=over('Select Episodes - '+count(list),find,out,el('p',list.length>1?list.length+' files are selected. Choose as many episodes for each.':''),actions(save));show()
  },
  async quality(list){
   const [qualities]=await options(oneKind(list)),old=list.length===1?list[0].quality:null
   const back=over('Select Quality - '+count(list),form(qualityFields(old||undefined,qualities),'Select Quality',async d=>{const quality=qualityOf(d,old,qualities);back();await set(list,{quality})}))
  },
  async languages(list){
   const [,all]=await options(oneKind(list)),old=list.length===1?list[0].languages:[]
   const back=over('Select Language - '+count(list),form([languagesField(old,all)],'Select Language',async d=>{if(!d.languages)throw Error('Choose at least one language');const languages=languagesOf(d,old,all);back();await set(list,{languages})}))
  },
  async releaseGroup(list){const back=over('Set Release Group - '+count(list),form([['releaseGroup','Release Group',list.length===1?list[0].releaseGroup||'':'']],'Set Release Group',async d=>{back();await set(list,{releaseGroup:d.releaseGroup.trim()})}))},
  async indexerFlags(list){const [,,all]=await options(oneKind(list)),back=over('Set Indexer Flags - '+count(list),form([flagsField(list.length===1?list[0].indexerFlags:0,all)],'Set Indexer Flags',async d=>{back();await set(list,{indexerFlags:flagsOf(d)})}))},
  async releaseType(list){const back=over('Select Release Type - '+count(list),form([['releaseType','Release Type',list.length===1&&list[0].releaseType||'unknown',releaseTypeChoices]],'Select Release Type',async d=>{back();await set(list,{releaseType:d.releaseType})}))}
 }
 // A cell that opens the choice for its file. One that lacks what an import needs says so once the file is ticked.
 const cell=(key,show)=>[x=>{
  const v=show(x),lacks=missing(x).includes(key)&&picks.has(x),off=key==='season'&&!x.series||key==='episodes'&&(!x.series||x.seasonNumber==null)
  const b=button('',()=>alter[key]([x]),'cellpick'+(lacks?' missing':''));b.append(...(v instanceof Node?[v]:[v?String(v):'—']))
  b.title=b.ariaLabel='Choose '+chooserNames[key];b.disabled=off;return b
 },true]
 const tvCell=(key,show)=>{const [draw]=cell(key,show);return [x=>isFilm(x)?'':draw(x),true]}
 const cells={relativePath:[x=>x.relativePath||x.path,true],kind:cell('kind',x=>isFilm(x)?'Movie':'Series'),[titleKey]:cell(titleKey,x=>x[x.kind]?.title),season:tvCell('season',x=>x.seasonNumber==null?'':x.seasonNumber||'Specials'),
  episodes:tvCell('episodes',x=>(x.episodes||[]).map(e=>e.episodeNumber+(e.absoluteEpisodeNumber&&x.series?.seriesType==='anime'?' ('+e.absoluteEpisodeNumber+')':'')+' - '+(e.title||'TBA')).join(', ')),releaseGroup:cell('releaseGroup',x=>x.releaseGroup),quality:cell('quality',x=>x.quality?qualityCell(x,false):''),
  languages:cell('languages',x=>(x.languages||[]).map(l=>l.name).join(', ')),size:[x=>x.size?size(x.size):''],releaseType:tvCell('releaseType',x=>releaseTypeChoices.find(c=>c[0]===x.releaseType)?.[1]),
  customFormats:[x=>{const n=el('span',scoreText(x.customFormatScore,x.customFormats));n.title=(x.customFormats||[]).map(f=>f.name).join(', ');return n}],indexerFlags:cell('indexerFlags',x=>flagNames(x.indexerFlags,lists[x.kind]?.[2]).join(', ')),
  rejections:[x=>{const why=(x.rejections||[]).map(r=>r.message||r.reason);return why.length?iconButton('Warn','Release Rejected: '+why.join(' • '),()=>over('Release Rejected',raw(el('p',x.relativePath||x.path)),block('messages',...why.map(w=>el('span',w)))),'state failed'):''}]}
 function draw(){
  if(failure)return body.replaceChildren(el('p',failure,'error'))
  if(!rows)return body.replaceChildren(el('p','Loading…'))
  const seen=rows,by=chooserOrder[choice.sort],turn=choice.down?-1:1,shown=seen.toSorted((a,b)=>{const [p,q]=[by(a),by(b)];return turn*(p<q?-1:p>q?1:0)||(chooserOrder.relativePath(a)<chooserOrder.relativePath(b)?-1:1)})
  choice.arranged=all.map(([key])=>[key,!(fixed&&key===titleKey)&&(kind||!['season','episodes','releaseType'].includes(key)||rows.some(x=>!isFilm(x)))&&(key!=='indexerFlags'||rows.some(x=>x.indexerFlags))])
  const out=el('div'),foot=block('chooserfoot')
  if(shown.length)listTable({columns:all,choice,cells,rows:shown,picks,titled:'relativePath',target:out,long:$('modal').open?'window':'page',sorted:key=>{sortBy(choice,key);draw()}})
  else out.append(el('p',unmapped?'No new files. Everything here is in the library already.':'No video files were found in the selected folder'))
  const mass=select([['','Select…'],...all.map(c=>c[0]).filter(k=>alter[k]&&!(fixed&&k===titleKey)).map(k=>[k,'Select '+chooserNames[k]])],'',async key=>{mass.value='';if(key)await alter[key](shown.filter(picks.has))});mass.ariaLabel='Change the selected files'
  const go_=button(label,submit,'primary'),drop=removes?button('Delete',remove,'danger'):'',how=modes?select([['','Choose Import Mode'],['move','Move Files'],['copy','Hardlink/Copy Files']],mode,v=>{mode=v;keepLast('import',{mode});foot.firstChild&&mark()}):''
  if(how)how.ariaLabel='Import mode'
  const mark=()=>{
   const list=chosen(),series=new Set(list.map(x=>x.series?.id)),seasons=new Set(list.map(x=>x.seasonNumber))
   const off=!list.length||!!busy||list.some(x=>missing(x).length);go_.disabled=off;mass.disabled=!list.length
   if(drop)drop.disabled=!list.length||list.some(x=>!idOf(x))
   const mixed=new Set(list.map(x=>x.kind)).size>1,films=list.some(isFilm)
   for(const o of mass.options){if([titleKey,'quality','languages','indexerFlags'].includes(o.value))o.disabled=mixed;if(o.value==='releaseType')o.disabled=films;if(o.value==='season')o.disabled=films||series.size!==1||series.has(undefined);if(o.value==='episodes')o.disabled=films||series.size!==1||series.has(undefined)||seasons.size!==1||seasons.has(undefined)}
   const lacks=list.flatMap(missing);say.textContent=busy||(lacks.length?'Choose '+wanted[lacks[0]]+' for each selected file':list.length?list.length+(list.length===1?' file selected':' files selected'):'')
  },say=el('small')
  picks.changed=()=>{mark();setTimeout(mark)}
  if(filters)body.replaceChildren(block('bar',select([['','All Files'],['1','Unmapped Files Only']],unmapped?'1':'',async v=>{unmapped=!!v;rows=undefined;picks.ids.clear();await me.load()})),out,foot);else body.replaceChildren(out,foot)
  foot.append(drop,mass,how,say,go_);mark()
 }
 async function remove(){
  const list=chosen(),film=kind==='movie'
  if(!confirm('Delete the '+list.length+' selected '+(film?'movie':'episode')+(list.length===1?' file, ':' files, ')+size(list.reduce((n,x)=>n+(x.size||0),0))+' in total? You can restore them in Library → Recycle Bin.'))return
  await callApp(kind,'DELETE',filePath(kind)+'/bulk',{body:{[film?'movieFileIds':'episodeFileIds']:[...new Set(list.map(idOf))]}})
  await done('Files deleted')
 }
 const sameTitle=(x,old)=>x.kind===old.kind&&x[x.kind]?.id===old[old.kind]?.id&&(isFilm(x)||x.seasonNumber===old.seasonNumber&&String((x.episodes||[]).map(e=>e.id).sort())===String((old.episodes||[]).map(e=>e.id).sort()))
 async function submit(){
  const list=chosen()
  if(modes&&!mode)throw Error('Choose an import mode')
  const taken=new Set(),edits={movie:[],series:[]},files={movie:[],series:[]}
  for(const x of list){
   const old=original.get(x.id),film=isFilm(x)
   if(idOf(x)&&sameTitle(x,old)){const now=changesOf({quality:x.quality,languages:x.languages,releaseGroup:x.releaseGroup||'',indexerFlags:x.indexerFlags||0,...film?{}:{releaseType:x.releaseType||''}},old);if(Object.keys(now).length)edits[x.kind].push({id:idOf(x),...now});continue}
   for(const e of x.episodes||[]){if(taken.has(e.id))throw Error('Two of the selected files have the same episode: '+episodeNumber(e)+' '+(e.title||''));taken.add(e.id)}
   files[x.kind].push({path:x.path,folderName:x.folderName,...film?{movieId:x.movie.id}:{seriesId:x.series.id,episodeIds:x.episodes.map(e=>e.id),releaseType:x.releaseType},releaseGroup:x.releaseGroup,quality:x.quality,languages:x.languages,indexerFlags:x.indexerFlags,downloadId:x.downloadId,[film?'movieFileId':'episodeFileId']:idOf(x)})
  }
  const total=files.movie.length+files.series.length,failed=[]
  for(const of of ['movie','series'])if(edits[of].length)await callApp(of,'PUT',filePath(of)+'/bulk',{body:edits[of]})
  if(total)busy='Importing…';draw()
  // What one app could not import does not keep the other from trying.
  for(const of of ['movie','series'])if(files[of].length)try{await runTask(of,{name:'ManualImport',files:files[of],importMode:modes?mode:'auto',...of==='movie'?{}:{priority:'high'}})}catch(e){failed.push(e.message)}
  busy=''
  if(failed.length){if(modes)await me.load();else draw();throw Error(failed.join('. '))}
  await done(total?'Imported '+total+(total===1?' file':' files'):'Files saved')
 }
 const me={body,async load(){
  if(modes&&['move','copy'].includes(lastChoices('import').mode))mode=lastChoices('import').mode
  draw()
  try{
   const found=new Map(),ask={...query,...filters?{filterExistingFiles:unmapped}:{}}
   // A file of a download may be in both lists. The one that knows its title counts.
   for(const [of,list] of await Promise.all((kind?[kind]:['movie','series']).map(async of=>[of,await callApp(of,'GET','manualimport',{query:ask})])))for(const x of list)if(!found.get(x.path)?.[found.get(x.path).kind])found.set(x.path,{...x,kind:of})
   rows=[...found.values()];failure='';original=new Map(rows.map(x=>[x.id,structuredClone(x)]))
   for(const of of ['movie','series'])if(rows.some(x=>x.kind===of&&x.indexerFlags))await options(of)
   // What is complete is ticked, unless these files are in the library already.
   if(!fixed)for(const x of rows)if(!missing(x).length&&x.size>0)picks.ids.add(x.id)
  }catch(e){failure='The files could not be read. '+e.message}
  if(body.isConnected)draw()
 }}
 return me
}
async function manageFiles(kind,title,query,done=finished){
 const list=fileChooser(kind,{query,fixed:true,removes:true,done,label:'Apply'})
 popup(title,list.body);widen();await list.load()
}
// What finished downloads hold, for the person to say what it is.
async function importDownloads(rows){
 const kinds=new Set(rows.map(x=>x.kind)),ids=[...new Set(rows.map(x=>x.downloadId).filter(Boolean))]
 const list=fileChooser(kinds.size===1?[...kinds][0]:'',{query:{downloadIds:ids.join()},modes:true,done:finished})
 popup('Manual Import'+(rows.length===1&&rows[0].title?' - '+rows[0].title:''),list.body);widen();await list.load()
}

// Folders of Manual Import that this browser remembers: the last ten that were used, and those the person marked.
const importFolders=()=>({recent:[],favorite:[],...stored('importfolders')})
function keepFolders(change){const all=importFolders();change(all);localStorage.importfolders=JSON.stringify(all)}
const usedFolder=folder=>keepFolders(all=>{all.recent=[{folder,at:new Date().toISOString()},...all.recent.filter(r=>r.folder!==folder)].slice(0,10)})
function keptFolders(pick){
 const box=block('folderlists'),draw=()=>{
  const {recent,favorite}=importFolders(),liked=folder=>favorite.includes(folder);box.replaceChildren()
  const heart=folder=>{const b=iconButton('Heart',liked(folder)?'Remove from Favorite Folders':'Add to Favorite Folders',()=>{keepFolders(all=>{all.favorite=liked(folder)?all.favorite.filter(f=>f!==folder):[...all.favorite,folder].sort()});draw()},liked(folder)?'on':'');b.setAttribute('aria-pressed',String(liked(folder)));return b}
  const name=folder=>raw(link(folder,()=>pick(folder)))
  if(favorite.length){box.append(el('h3','Favorite Folders'));table(['Folder','Actions'],favorite,f=>[name(f),actions(heart(f))],box)}
  if(recent.length){box.append(el('h3','Recent Folders'));table(['Folder','Last Used','Actions'],recent,r=>[name(r.folder),dateCell(r.at),actions(heart(r.folder),iconButton('Delete','Remove from Recent Folders',()=>{keepFolders(all=>{all.recent=all.recent.filter(x=>x.folder!==r.folder)});draw()}))],box)}
 }
 draw();return box
}

// Preview Rename for the files of a film, a series or one of its seasons.
async function organize(kind,title,query,path,format){
 popup(title,el('p','Loading…'));widen()
 const film=kind==='movie',key=film?'movieFileId':'episodeFileId'
 const [files,naming]=await Promise.all([callApp(kind,'GET','rename',{query}),callApp(kind,'GET','config/naming')])
 if(!files.length)return popup(title,el('p',naming[film?'renameMovies':'renameEpisodes']?'All files already have the right names.':'Renaming is turned off in Settings → Media Management, so there is nothing to do.'))
 const picks=makePicks(new Set(files.map(f=>f[key])),f=>f[key]),out=block('renames')
 const go_=button('Organize',async()=>{
  const some=files.filter(picks.has).map(f=>f[key]),{seasonNumber,...owner}=query
  await runTask(kind,{name:'RenameFiles',...owner,files:some});await finished(some.length===1?'Renamed 1 file':'Renamed '+some.length+' files')
 },'primary')
 picks.changed=()=>{const off=!files.some(picks.has);go_.disabled=off;setTimeout(()=>{go_.disabled=off})}
 popup(title,raw(el('p',tr('Paths are relative to')+' '+path)),raw(el('p',tr('Naming pattern')+': '+naming[format])),out,actions(go_,button('Cancel',()=>$('modal').close())));widen()
 listTable({columns:[column('names','File names',true)],choice:{arranged:[['names',true]]},rows:files,picks,titled:'names',target:out,cells:{names:[f=>block('messages',el('span','− '+f.existingPath,'gone'),el('span','+ '+f.newPath,'new')),true]}})
}
