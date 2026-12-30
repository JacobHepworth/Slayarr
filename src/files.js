// Windows about films, episodes and their files: editing a title, moving its folder and deleting it, the table of its
// files with what they hold, their history, and the list in which files get their title, quality and languages.
const callApp=(kind,method,path,{query,body}={})=>api('call',{kind,method,path,...query&&{query:String(new URLSearchParams(query))},...body&&{body:JSON.stringify(body)}})
const tagNames=(ids,tags)=>(ids||[]).map(id=>tags.find(t=>t.id===id)?.label).filter(Boolean).join(', ')
// A window over the one that is open, which then comes back as it was. Gives the way back.
function over(title,...nodes){
 const modal=$('modal'),back=$('back')
 if(!modal.open){popup(title,...nodes);return ()=>modal.close()}
 const name=$('dialogTitle').textContent,hidden=back.hidden,fn=back.onclick,wide=modal.classList.contains('wide'),kept=block('covered',...[...$('content').childNodes].filter(n=>n.id!=='problem'))
 kept.hidden=true;popup(title,...nodes);$('content').append(kept)
 const again=()=>{popup(name,...kept.childNodes);back.hidden=hidden;back.onclick=fn;modal.classList.toggle('wide',wide)}
 back.onclick=again;back.hidden=false;return again
}
function widen(){$('modal').classList.add('wide')}
// Closes the window and shows the page as it is now, at the same place.
async function finished(text){
 const y=scrollY
 for(const f of $('content').querySelectorAll('form'))delete f.kept
 $('modal').close();await render();scrollTo(0,y);note(text)
}
async function copyText(text,name=text){
 if(navigator.clipboard)await navigator.clipboard.writeText(text)
 else{const x=el('textarea');x.value=text;document.body.append(x);x.select();document.execCommand('copy');x.remove()}
 note('Copied '+name)
}
// Starts a task and waits until it has ended.
async function runTask(kind,body){
 let job=await callApp(kind,'POST','command',{body})
 while(['queued','started'].includes(job.status)){
  await new Promise(r=>setTimeout(r,400))
  const now=(await callApp(kind,'GET','command')).find(c=>c.id===job.id);if(!now)break;job=now
 }
 if(job.status==='failed'||job.result==='unsuccessful')throw Error(job.exception||job.message||'The task failed')
 return job
}

// Titles
async function editTitle(row){
 const {kind}=row,film=kind==='movie',[x,roots,tags,languages]=await Promise.all([callApp(kind,'GET',kind+'/'+row.id),rootChoices(kind),callApp(kind,'GET','tag'),film?[]:callApp(kind,'GET','language')])
 const place=roots.short(x.path),profile=['target','Quality Profile',x.qualityProfileId,qualities]
 const f=form([['monitored','Monitored',Number(x.monitored),addYes,false,{help:film?'Search for the movie and grab it when it is available':'Search for monitored episodes and grab them'}],
  ...film?[availabilityOf(x.minimumAvailability),profile]:[['newSeasons','Monitor New Seasons',x.monitorNewItems||'all',[['all','All New Seasons'],['none','No New Seasons']],false,{help:'What happens to seasons that are announced later'}],
   ['folders','Use Season Folder',Number(x.seasonFolder),addYes,false,{help:'Sort episodes into a folder for each season'}],profile,
   ['type','Series Type',x.seriesType,typeChoices,false,{help:'How releases are numbered, for searching and for names of files'}],
   ['language','Language',x.language?.id,languages.filter(l=>l.id>0).map(l=>[l.id,l.name]),false,{help:'For the names and summaries of the series and its episodes'}]],
  ['path','Path',place,'folder',true],['tags','Tags, separated by commas',tagNames(x.tags,tags)],...film&&!x.tmdbId?[['air','Release date',row.air||'','date']]:[]],'Save',async d=>{
  const before=f.kept,other=k=>String(before[k])!==d[k],path=d.path.trim().replace(/\/+$/,''),moved=path!==place
  const save=async files=>{
   const body={id:x.id}
   if(other('monitored'))body.monitored=d.monitored==='1'
   if(other('target'))body.qualityProfileId=Number(d.target)
   if(other('tags'))body.tags=await tagNumbers(kind,d.tags)
   if(film){if(other('minimum'))body.minimumAvailability=d.minimum}
   else{
    if(other('newSeasons'))body.monitorNewItems=d.newSeasons
    if(other('folders'))body.seasonFolder=d.folders==='1'
    if(other('type'))body.seriesType=d.type
    if(other('language'))body.language={id:Number(d.language)}
   }
   if(moved)body.path=path
   if(Object.keys(body).length>1)await callApp(kind,'PUT',kind+'/'+x.id,{query:{moveFiles:files},body})
   if('air' in d&&other('air'))await api('save',{id:row.id,title:row.title,kind,target:d.target,air:d.air,tag:d.tags,minimum:''})
   await finished('Saved '+x.title)
  }
  if(!moved)return save(false)
  over('Move Files',raw(el('p','From '+place)),raw(el('p','To '+path)),el('p','Should Slayarr move the files to the new folder?'),actions(button("No, I'll Move the Files Myself",()=>save(false)),button('Yes, Move the Files',()=>save(true),'primary')))
 })
 suggestTags(f.elements.tags,tags.map(t=>t.label));raw(f.elements.target)
 const field=f.elements.path;raw(field)
 field.after(button('Root Folder',()=>{
  const now=roots.find(r=>field.value.startsWith(r[0]+'/')),pick=form([['root','Root Folder',now?.[0]??roots[0]?.[0],roots,true]],'Update Path',async d=>{
   const {folder}=await callApp(kind,'GET',kind+'/'+x.id+'/folder')
   back();field.value=d.root+'/'+folder;field.dispatchEvent(new Event('change',{bubbles:true}))
  })
  newRoot(pick.elements.root,kind)
  const back=over(film?'Update Movie Path':'Update Series Path',pick)
 },'','Library'))
 f.lastElementChild.prepend(button('Delete',()=>removeTitle(row),'danger'))
 popup('Edit - '+x.title,asking(f))
}
async function removeTitle(i){
 const {kind}=i,film=kind==='movie',[x,roots]=await Promise.all([callApp(kind,'GET',kind+'/'+i.id),rootChoices(kind)])
 const s=x.statistics||{},count=(film?s.movieFileCount:s.episodeFileCount)||0,place=roots.short(x.path||''),named=count+(film?' movie file':' episode file')+(count===1?'':'s')
 const f=lastingForm('remove-'+kind,['exclude'],[...i.tmdb?[['exclude','Add List Exclusion',0,addYes,false,{help:'Import lists will not add it again'}]]:[],
  ['files',count?'Delete '+(film?count===1?'Movie File':count+' Movie Files':count===1?'Episode File':count+' Episode Files'):film?'Delete Movie Folder':'Delete Series Folder',0,addYes,false,{help:count?'Otherwise the files stay on disk, and scans skip them until you restore them in Library → Unlisted Files':''}]],'Delete',async d=>{
  const at=page,v=await api('remove-title',{id:i.id||'',kind,title:i.title,...d})
  $('modal').close()
  // Its own page has nothing left to show.
  if(titlePages.includes(at))openLibrary(kind)
  await render();note(v.message??(v.changes+' library changes'))
 })
 const warning=block('warning',el('p','The files of this title in '+place+' will be deleted.'),count?el('p',named+', '+size(s.sizeOnDisk||x.sizeOnDisk||0)+' in total. They can be restored in Library → Recycle Bin.'):''),files=f.elements.files
 const tell=()=>{warning.hidden=files.value!=='1'};files.addEventListener('change',tell);tell()
 f.lastElementChild.before(raw(warning));f.querySelector('.primary').classList.add('danger')
 popup('Delete - '+x.title,raw(block('folderline',icon('Library'),el('span',place))),f)
}

// Files
// Files name languages by codes of three letters, some of which only libraries use.
const libraryCodes={alb:'sqi',arm:'hye',baq:'eus',bur:'mya',chi:'zho',cze:'ces',dut:'nld',fre:'fra',geo:'kat',ger:'deu',gre:'ell',ice:'isl',mac:'mkd',mao:'mri',may:'msa',per:'fas',rum:'ron',slo:'slk',tib:'bod',wel:'cym'}
function languageName(code){
 const c=(code||'').split('_')[0].toLowerCase();if(!c||c==='und')return 'Unknown'
 try{return new Intl.DisplayNames([prefs?.locale||'en'],{type:'language'}).of(libraryCodes[c]||c)}catch{return code}
}
function streamLanguages(streams=[]){
 const all=[...new Set(streams.map(s=>languageName(s.language)))],n=raw(el('span',all.length>3?all.slice(0,2).join(', ')+', '+(all.length-2)+' more':all.join(', ')))
 if(all.length>3)n.title=all.join(', ');return n
}
function bitrate(n){const k=n>=1e6?2:1;return Number((n/1000**k).toFixed(1))+(k>1?' Mb/s':' kb/s')}
const summedUp=['audioBitrate','audioChannels','audioCodec','audioLanguages','audioStreamCount','subtitles']
function mediaDetails(file){
 const m=file.mediaInfo,rows=[]
 for(const [key,v] of Object.entries(m)){
  if(!v||key==='id'||summedUp.includes(key)&&(m.audioStreams||m.subtitleStreams))continue
  if(key==='audioStreams')v.forEach((s,n)=>{const name=languageName(s.language);rows.push(['Audio Stream #'+(n+1),[name,s.title!==name&&s.title,s.codec||'Unknown',(s.channels||0)+'ch',s.channelPositions||'Unknown',s.bitrate?bitrate(s.bitrate):''].filter(Boolean).join(' / ')])})
  else if(key==='subtitleStreams'){
   const list=el('span',v.length?'':'None');v.forEach((s,n)=>{const name=languageName(s.language),one=el('span',name);one.title=[s.format?.toUpperCase()||'Unknown',s.title!==name&&s.title,s.forced&&'Forced',s.hearingImpaired&&'Hearing impaired'].filter(Boolean).join(' | ');if(n)list.append(' / ');list.append(one)})
   rows.push(['Subtitles',list])
  }else rows.push([wordsOf(key),/Bitrate$/.test(key)?bitrate(v):String(v)])
 }
 over('Details',raw(el('p',file.relativePath)),factList(rows),actions(button('Close',()=>$('modal').close())))
}
// What a file shows in a column of a table. `flags` of the context are the names of the indexer flags.
const flagNames=(n,flags=[])=>flags.filter(f=>n&f.id).map(f=>f.name)
const flagsCell=(n,flags)=>{const all=flagNames(n,flags);if(!all.length)return '';const s=el('span','','state');s.append(icon('Flag'));s.role='img';s.title=s.ariaLabel='Indexer flags: '+all.join(', ');return s}
const fileParts={
 path:f=>f.path,relativePath:f=>f.relativePath,videoCodec:f=>f.mediaInfo?.videoCodec,videoDynamicRangeType:f=>f.mediaInfo?.videoDynamicRangeType,
 audioInfo:f=>{const m=f.mediaInfo||{},s=m.audioStreams?.[0]||{codec:m.audioCodec,channels:m.audioChannels};return [s.codec,s.channels&&Number(s.channels).toFixed(1)].filter(Boolean).join(' - ')},
 audioLanguages:f=>streamLanguages(f.mediaInfo?.audioStreams),subtitleLanguages:f=>streamLanguages(f.mediaInfo?.subtitleStreams),size:f=>f.size?size(f.size):'',languages:languagesCell,quality:f=>qualityCell(f),
 releaseGroup:f=>f.releaseGroup,customFormats:formatsCell,customFormatScore:scoreCell,indexerFlags:(f,me)=>flagsCell(f.indexerFlags,me.flags),dateAdded:f=>dateCell(f.dateAdded)
}
const fileNames={relativePath:'Relative Path',videoCodec:'Video Codec',videoDynamicRangeType:'Video Dynamic Range',audioInfo:'Audio Info',audioLanguages:'Audio Languages',subtitleLanguages:'Subtitle Languages',size:'Size',languages:'Languages',quality:'Quality',releaseGroup:'Release Group',customFormats:'Formats',customFormatScore:'Custom Format Score',indexerFlags:'Indexer Flags',dateAdded:'Added',actions:'Actions'}
const movieFileColumns=columnsOf(fileNames,'relativePath size customFormatScore dateAdded','relativePath videoCodec videoDynamicRangeType audioInfo audioLanguages subtitleLanguages size languages quality releaseGroup customFormats customFormatScore indexerFlags dateAdded actions','relativePath videoCodec audioInfo size languages quality releaseGroup customFormats customFormatScore actions')
const movieFileCells={...Object.fromEntries(Object.entries(fileParts).map(([key,show])=>[key,[show,['relativePath','releaseGroup'].includes(key)]])),
 actions:[(f,me)=>actions(iconButton('Edit','Edit Movie File',()=>editFile('movie',f)),...f.mediaInfo?[iconButton('Info','Details',()=>mediaDetails(f))]:[],iconButton('Delete','Delete File',()=>deleteFile('movie',f)))]}
function movieFiles(file,flags){
 const box=block('filetable'),saved=stored('moviefiles')||{},choice={sort:'relativePath',down:false,...saved,arranged:arrange(movieFileColumns,saved.arranged,['actions'])}
 const draw=()=>{box.replaceChildren();if(file)listTable({columns:movieFileColumns,choice,cells:movieFileCells,rows:[file],context:{flags},titled:'relativePath',target:box,sorted:key=>{sortBy(choice,key);save()}});else box.append(el('p','No movie files to manage.'))}
 const save=()=>{localStorage.moviefiles=JSON.stringify(choice);draw()}
 $('results').append(block('partname',el('h3','Files'),iconButton('View','Table Options',()=>tableOptions({columns:movieFileColumns,choice,save,fixed:['actions']}))),box);draw()
}
function extraFiles(rows){
 $('results').append(el('h3','Extra Files'))
 if(rows.length)table(['Relative Path','Extension','Type','Details'],rows,x=>[raw(el('span',x.relativePath)),x.extension,x.type[0].toUpperCase()+x.type.slice(1),raw(el('span',[x.title,...x.languageTags||[]].filter(Boolean).join(', ')))])
 else $('results').append(el('p','No extra files to manage.'))
}
const fileChoices=kind=>Promise.all([qualityRows(kind),callApp(kind,'GET','language'),callApp(kind,'GET','indexerflag')])
function qualityFields(q,qualities){
 const r=q?.revision||{};return [['quality','Quality',q?.quality.id??'',[...q?[]:[['','Choose…']],...qualities]],['proper','Proper',Number(r.version>1),addYes],['real','Real',Number(r.real>0),addYes]]
}
// What the fields say. The parts nobody changed stay, such as whether a proper was a repack.
function qualityOf(d,old,qualities){
 if(!d.quality)throw Error('Choose a quality')
 const id=Number(d.quality),r=old?.revision||{version:1,real:0,isRepack:false},proper=Number(d.proper)===Number(r.version>1),real=Number(d.real)===Number(r.real>0)
 if(old&&id===old.quality.id&&proper&&real)return old
 return {quality:id===old?.quality.id?old.quality:{id,name:qualities.find(q=>q[0]===id)?.[1]},revision:{version:proper?r.version:d.proper==='1'?2:1,real:real?r.real:Number(d.real),isRepack:proper&&!!r.isRepack}}
}
const languagesField=(chosen,all)=>['languages','Languages',(chosen||[]).map(l=>l.id),{many:all.filter(l=>l.id>=0).map(l=>[l.id,l.name])}]
function languagesOf(d,old,all){
 if(d.languages===(old||[]).map(l=>l.id).toSorted((a,b)=>all.findIndex(l=>l.id===a)-all.findIndex(l=>l.id===b)).join())return old||[]
 if(!d.languages)throw Error('Choose at least one language')
 return d.languages.split(',').map(id=>{const l=all.find(l=>l.id===Number(id));return {id:l.id,name:l.name}})
}
const flagsField=(n,all)=>['flags','Indexer Flags',all.filter(f=>n&f.id).map(f=>f.id),{many:all.map(f=>[f.id,f.name])}]
const flagsOf=d=>d.flags?d.flags.split(',').reduce((n,id)=>n+Number(id),0):0
const filePath=kind=>kind==='movie'?'moviefile':'episodefile'
const changesOf=(now,old)=>Object.fromEntries(Object.entries(now).filter(([k,v])=>JSON.stringify(v)!==JSON.stringify(old[k]??(typeof v==='string'?'':typeof v==='number'?0:null))))
async function editFile(kind,file,done=()=>finished('File details saved')){
 const film=kind==='movie',[qualities,languages,flags]=await fileChoices(kind)
 const f=form([...qualityFields(file.quality,qualities),languagesField(file.languages,languages),flagsField(file.indexerFlags,flags),...film?[['edition','Edition',file.edition||'']]:[],['releaseGroup','Release Group',file.releaseGroup||''],['sceneName','Original release name',file.sceneName||'']],'Save',async d=>{
  const now={quality:qualityOf(d,file.quality,qualities),languages:languagesOf(d,file.languages,languages),indexerFlags:flagsOf(d),...film&&{edition:d.edition.trim()},releaseGroup:d.releaseGroup.trim(),sceneName:d.sceneName.trim()},body=changesOf(now,file)
  if(Object.keys(body).length)await callApp(kind,'PUT',filePath(kind)+'/bulk',{body:[{id:file.id,...body}]})
  await done()
 })
 over((film?'Edit Movie File':'Edit Episode File')+' - '+file.relativePath,asking(f))
}
const binNote='You can restore it in Library → Recycle Bin.'
async function deleteFile(kind,file,done=()=>finished('File deleted')){
 if(!confirm('Delete “'+(file.relativePath||file.path)+'”? '+binNote))return
 await callApp(kind,'DELETE',filePath(kind)+'/'+file.id);await done()
}

// History of a film, a series, a season or an episode. `back` shows again what holds the list.
async function historyList(kind,query,{path='history/'+kind,episodes,series,back}){
 let rows
 const load=async()=>{rows=(await callApp(kind,'GET',path,{query})).map(x=>({...x,kind}))}
 const act=async(_,__,[x])=>{await callApp(kind,'POST','history/failed/'+x.id);return {}},list={act,load:async()=>{await load();await back()}}
 const mark=async x=>{if(!confirm('Mark “'+x.sourceTitle+'” as failed? It goes to the blocklist, and Slayarr may search for another release.'))return;await act('',{},[x]);await list.load();note('Marked as failed')}
 list.node=()=>rows.length?table(['Event',...episodes?['Episode']:[],'Source Title','Languages','Quality','Custom Formats','Custom Format Score','Date','Actions'],rows,x=>{
  const e=episodes?.find(e=>e.id===x.episodeId)
  return [eventCell(x),...episodes?[e?episodeNumber(e,series):'']:[],raw(el('span',x.sourceTitle)),languagesCell(x),qualityCell(x),formatsCell(x),scoreCell(x),dateCell(x.date),
   actions(iconButton('Info','Details',()=>{eventDetails(x,list);$('back').onclick=()=>run(back);$('back').hidden=false}),...x.eventType==='grabbed'?[iconButton('Ignore','Mark as Failed',()=>mark(x))]:[])]
 },null):el('p','No history')
 await load();return list
}
async function fileHistory(kind,query,title='History',more={}){
 const show=()=>{popup(title,list.node());widen()},list=await historyList(kind,query,{...more,back:show});show()
}
