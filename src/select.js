// What the library does with many titles at once: its tools, the bar of its select mode and the windows of that bar.
let selectMode=false
const chosenKey=x=>x.row.kind+':'+x.row.id
const byKind=rows=>['movie','series'].map(kind=>[kind,rows.filter(x=>x.row.kind===kind)]).filter(k=>k[1].length)
const idsOf=(kind,rows)=>({[kind==='movie'?'movieIds':'seriesIds']:rows.map(x=>x.row.id)})
const titlesCount=(rows,kind)=>rows.length+' '+(kind==='movie'?rows.length===1?'movie':'movies':kind==='series'?'series':rows.length===1?'title':'titles')
const eachKind=async(rows,make)=>{for(const [kind,some] of byKind(rows))await make(kind,some)}
const startTask=(kind,body)=>callApp(kind,'POST','command',{body})
// Reads fields that say No Change as nothing.
const sameChoice=['','No Change']
async function editMany(rows){
 const kinds=byKind(rows),kind=kinds.length===1?kinds[0][0]:'',roots=kind?await rootChoices(kind):[],languages=kind==='series'?await callApp(kind,'GET','language'):[]
 const yes=[sameChoice,['1','Yes'],['0','No']]
 const f=form([
  ...kind==='series'?[['language','Language','',[sameChoice,...languages.filter(l=>l.id>0).map(l=>[l.id,l.name])],false,{help:'For the names and summaries of the series and its episodes'}]]:[],
  ['monitored','Monitored','',[sameChoice,['1','Monitored'],['0','Unmonitored']]],
  ...kind==='series'?[['news','Monitor New Seasons','',[sameChoice,['all','All New Seasons'],['none','No New Seasons']]]]:[],
  ['target','Quality Profile','',[sameChoice,...qualities]],
  ...kind==='movie'?[['minimum',availability[1],'',[sameChoice,...availability[3]]]]:[],
  ...kind==='series'?[['type','Series Type','',[sameChoice,...typeChoices]],['folders','Season Folder','',yes]]:[],
  ...kind?[['root','Root Folder','',[sameChoice,...roots],false,{help:'Another root folder can also move the files'}]]:[]],'Apply Changes',d=>{
  const save=async files=>{
   const body={}
   if(d.monitored)body.monitored=d.monitored==='1'
   if(d.target)body.qualityProfileId=Number(d.target)
   if(d.minimum)body.minimumAvailability=d.minimum
   if(d.news)body.monitorNewItems=d.news
   if(d.type)body.seriesType=d.type
   if(d.folders)body.seasonFolder=d.folders==='1'
   if(d.language)body.language={id:Number(d.language)}
   if(d.root)Object.assign(body,{rootFolderPath:d.root,moveFiles:files})
   if(!Object.keys(body).length)return $('modal').close()
   await eachKind(rows,(of,some)=>callApp(of,'PUT',of+'/editor',{body:{...idsOf(of,some),...body}}))
   await finished('Updated '+titlesCount(rows,kind))
  }
  if(!d.root)return save(false)
  over('Move Files',raw(el('p','To '+d.root)),el('p','Should Slayarr move the files of '+titlesCount(rows,kind)+' to the new root folder?'),actions(button("No, I'll Move the Files Myself",()=>save(false)),button('Yes, Move the Files',()=>save(true),'primary')))
 })
 if(kind)newRoot(f.elements.root,kind)
 popup('Edit Selected '+({movie:'Movies',series:'Series'}[kind]||'Titles'),el('p',titlesCount(rows,kind)+' selected'),kind?'':el('p','Movies and series have only these settings in common. Choose titles of one type to change the others.'),asking(f))
}
async function tagMany(rows){
 const known=[...new Set((await Promise.all(byKind(rows).map(([kind])=>callApp(kind,'GET','tag')))).flat().map(t=>t.label))]
 applyTagsWindow(rows.map(x=>x.row.tag||''),known,'titles',async d=>{
  await eachKind(rows,async(kind,some)=>callApp(kind,'PUT',kind+'/editor',{body:{...idsOf(kind,some),tags:await tagNumbers(kind,d.tags),applyTags:d.how}}))
  await finished('Tags of '+titlesCount(rows)+' changed')
 })
}
// The window that adds, removes or replaces tags. `lists` holds those that each of the things has now, and `what` names the things.
function applyTagsWindow(lists,known,what,save,...before){
 const had=[...new Set(lists.flatMap(text=>text.split(',').map(t=>t.trim()).filter(Boolean)))].sort(),result=block('labels tagresult')
 const read=text=>[...new Set(text.split(',').map(t=>t.trim().toLowerCase()).filter(Boolean))]
 const f=form([['tags','Tags, separated by commas',''],['how','Apply Tags','add',[['add','Add','Adds these tags to those the '+what+' have'],['remove','Remove','Takes these tags away'],['replace','Replace','Only these tags stay. Without any, all are cleared']]]],'Apply',save),{tags,how}=f.elements
 // What the titles will have, before anything is saved.
 const tell=()=>{
  const typed=read(tags.value),gone=t=>how.value==='remove'&&typed.includes(t)||how.value==='replace'&&!typed.includes(t)
  result.replaceChildren(...had.map(t=>{const b=raw(badge(t,gone(t)?'bad':''));if(gone(t))b.title='Will be removed';return b}),...how.value==='remove'?[]:typed.filter(t=>!had.includes(t)).map(t=>{const b=raw(badge(t,'good'));b.title='Will be added';return b}))
 }
 suggestTags(tags,known);for(const x of [tags,how])for(const type of ['input','change'])x.addEventListener(type,tell);tell()
 f.lastElementChild.before(el('h3','Result'),result);popup('Set Tags',...before,asking(f))
}
function renameMany(rows){
 popup('Organize Selected',el('p','To see the new names first, open a title and choose Preview Rename.'),el('p','Rename all files of '+titlesCount(rows)+'?'),raw(block('messages',...rows.map(x=>el('span',x.title)))),actions(button('Organize',async()=>{
  note('Renaming…');await eachKind(rows,(kind,some)=>runTask(kind,{name:kind==='movie'?'RenameMovie':'RenameSeries',...idsOf(kind,some)}))
  await finished('Renamed the files of '+titlesCount(rows))
 },'primary'),button('Cancel',()=>$('modal').close())))
}
function deleteMany(rows){
 const kinds=byKind(rows),kind=kinds.length===1?kinds[0][0]:'',filesOf=x=>(x.row.kind==='movie'?x.statistics?.movieFileCount:x.statistics?.episodeFileCount)||0
 const files=rows.reduce((n,x)=>n+filesOf(x),0),bytes=rows.reduce((n,x)=>n+(x.statistics?.sizeOnDisk||0),0),list=block('messages'),sum=el('p','','error')
 const f=lastingForm('remove-'+(kind||'titles'),['exclude'],[['exclude','Add List Exclusion',0,addYes,false,{help:'Import lists will not add these titles again'}],['files','Delete Folders and Files',0,addYes,false,{help:'Otherwise the files stay on disk, and scans skip them until you restore them in Library → Unlisted Files'}]],'Delete',async d=>{
  await eachKind(rows,async(of,some)=>{await api('remove-titles',{kind:of,ids:some.map(x=>x.row.id).join(),...d});for(const x of some)chosen.delete(chosenKey(x))})
  await finished('Deleted '+titlesCount(rows,kind))
 }),tell=()=>{
  const all=f.elements.files.value==='1',facts=x=>[x.path,filesOf(x)&&filesOf(x)+(filesOf(x)===1?' file':' files')+', '+size(x.statistics?.sizeOnDisk||0)].filter(Boolean).join(' • ')
  list.replaceChildren(...rows.map(x=>el('span',x.title+(all?' • '+facts(x):''))))
  sum.textContent=all&&files?files+(files===1?' file':' files')+', '+size(bytes)+' in total. They can be restored in Library → Recycle Bin.':''
 }
 f.elements.files.addEventListener('change',tell);tell()
 f.lastElementChild.before(sum);f.querySelector('.primary').classList.add('danger')
 popup('Delete Selected '+({movie:'Movies',series:'Series'}[kind]||'Titles'),el('p','Delete '+titlesCount(rows,kind)+'?'),raw(list),f)
}
// The bar below the library while titles are selected.
function selectBar(kind,selected){
 const count=el('strong','','pickcount'),buttons=[button('Edit',()=>editMany(selected())),button('Rename Files',()=>renameMany(selected())),...kind==='series'?[button('Update Monitoring',()=>monitorEpisodes(selected().map(x=>({id:x.row.id,title:x.title}))))]:[],button('Set Tags',()=>tagMany(selected())),button('Delete',()=>deleteMany(selected()),'danger')]
 const bar=block('selectbar pickbar',...buttons,count)
 const mark=()=>{const all=selected();count.textContent=titlesCount(all,kind)+' selected';for(const b of buttons)b.disabled=!all.length}
 return {bar,mark}
}
// Colours and numbers below the list. `rows` are the titles that it shows.
const legends={
 movie:[['good','Downloaded, monitored'],['','Downloaded, not monitored'],['bad','Missing, monitored and considered available'],['warn','Missing, not monitored'],['busy','Queued'],['blue','Not released yet']],
 series:[['blue','Continuing, all episodes downloaded'],['good','Ended, all episodes downloaded'],['bad','Missing episodes, monitored'],['warn','Missing episodes, not monitored'],['busy','Downloading']],
 '':[['good','Complete, and nothing more is to come'],['blue','Not released yet, or complete so far'],['bad','Missing, monitored'],['warn','Missing, not monitored'],['busy','Downloading'],['','Downloaded, not monitored']]
}
function libraryFooter(kind,rows){
 const sum=of=>rows.reduce((n,x)=>n+(of(x)||0),0),count=test=>rows.filter(test).length,watched=count(x=>x.monitored),tv=x=>x.row.kind==='series'
 const both=[['Monitored',watched],['Unmonitored',rows.length-watched]],bytes=[['Total File Size',size(sum(x=>x.statistics?.sizeOnDisk))]]
 const episodes=[['Episodes',sum(x=>tv(x)&&x.statistics?.episodeCount)],['Files',sum(x=>tv(x)&&x.statistics?.episodeFileCount)]],ended=count(x=>tv(x)&&x.status==='ended')
 const parts=kind==='movie'?[[['Movies',rows.length],['Movie Files',count(x=>x.hasFile)]],both,bytes]:kind==='series'?[[['Series',rows.length],['Ended',ended],['Continuing',rows.length-ended]],both,episodes,bytes]:
  [[['Movies',count(x=>!tv(x))],['Movie Files',count(x=>!tv(x)&&x.hasFile)]],[['Series',count(tv)],...episodes],both,bytes]
 return block('libraryfooter',block('legend',...legends[kind].map(([colour,text])=>block('legenditem',el('span','','legendmark '+colour),el('span',text)))),...parts.map(p=>factList(p)))
}
