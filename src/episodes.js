// Episodes: the table of a season on the page of a series, and the window of one episode.
// Names from TheXEM and similar lists. Without a season, those of the whole series.
function otherNames(names,title,scene,season,sceneSeason){
 const whole=[],own=[],given=n=>n!==undefined&&n!==-1
 for(const n of names||[]){
  if(['unknown','unknown:tvdb','mixed'].includes(n.sceneOrigin))continue
  if(!given(n.seasonNumber)&&!given(n.sceneSeasonNumber)){
   if(n.title!==title&&(!n.sceneOrigin||!scene))whole.push(n);else if(n.sceneOrigin&&scene)own.push(n)
   continue
  }
  const at=n.sceneOrigin!=='tvdb'&&sceneSeason!==undefined?sceneSeason:season
  if(at!==undefined&&at===(given(n.seasonNumber)?n.seasonNumber:n.sceneSeasonNumber))own.push(n)
 }
 return season===undefined?whole:own
}
const nameList=names=>raw(block('messages',...names.map(n=>el('span',n.title+(n.comment?' ('+n.comment+')':'')))))
// The number, with what releases call the episode and what is not certain about it.
function numberCell(e,series){
 const anime=series.seriesType==='anime',text=e.episodeNumber+(anime&&e.absoluteEpisodeNumber?' ('+e.absoluteEpisodeNumber+')':''),names=otherNames(series.alternateTitles,null,series.useSceneNumbering,e.seasonNumber,e.sceneSeasonNumber)
 const facts=[['Season',e.sceneSeasonNumber],['Episode',e.sceneEpisodeNumber],['Absolute',anime?e.sceneAbsoluteEpisodeNumber:undefined],...names.length?[['Titles',nameList(names)]]:[]].filter(f=>f[1]!==undefined&&f[1]!==null)
 const unsure=[e.unverifiedSceneNumbering&&'The scene number has not been verified yet',anime&&!e.absoluteEpisodeNumber&&e.seasonNumber>0&&'The episode has no absolute number'].filter(Boolean)
 const number=facts.length?link(text,()=>popup('Scene Information',factList(facts))):el('span',text)
 if(!unsure.length)return number
 const mark=el('span','','state warned');mark.append(icon('Warn'));mark.role='img';mark.title=mark.ariaLabel=unsure.join('. ');return block('labels',number,mark)
}
const finales={series:'Series Finale',season:'Season Finale',midseason:'Midseason Finale'}
function episodeState(e,loading){
 if(loading)return isPending(loading)||!loading.size?stateCell(loading):progressCell({...loading,sizeLeft:Math.min(loading.sizeLeft??loading.sizeleft??0,loading.size*.999)})
 if(e.hasFile)return badge(e.episodeFile?.quality?.quality.name||'On disk',e.episodeFile?.qualityCutoffNotMet?'blue':'good')
 if(!e.airDateUtc)return badge('TBA')
 if(!e.monitored)return badge('Unmonitored')
 return Date.parse(e.airDateUtc)>Date.now()?badge('Upcoming','blue'):badge('Missing','bad')
}
const episodeFileParts='languages audioInfo videoCodec videoDynamicRangeType audioLanguages subtitleLanguages size releaseGroup customFormats customFormatScore indexerFlags'
const episodeColumns=columnsOf({...fileNames,monitored:'Monitored',episodeNumber:'#',title:'Title',path:'Path',airDateUtc:'Air Date',runtime:'Runtime',status:'Status'},'episodeNumber title path relativePath airDateUtc runtime size customFormatScore','monitored episodeNumber title path relativePath airDateUtc runtime '+episodeFileParts+' status actions','monitored episodeNumber title airDateUtc status actions')
const ofFile=key=>[(e,me)=>e.episodeFile?fileParts[key](e.episodeFile,me):'',['path','relativePath','releaseGroup'].includes(key)]
const episodeCells={...Object.fromEntries(('path relativePath '+episodeFileParts).split(' ').map(key=>[key,ofFile(key)])),
 monitored:[(e,me)=>{
  // With Shift, all episodes since the last one that was changed follow this one.
  const b=monitorButton(e.monitored,()=>{},!me.series.monitored&&!e.monitored)
  b.onclick=event=>run(async()=>{const from=me.rows.findIndex(x=>x.id===me.last.id),to=me.rows.indexOf(e),some=event.shiftKey&&from>=0?me.rows.slice(Math.min(from,to),Math.max(from,to)+1):[e];me.last.id=e.id
   const y=scrollY;await callApp('series','PUT','episode/monitor',{body:{episodeIds:some.map(x=>x.id),monitored:!e.monitored}});await render();scrollTo(0,y)})
  return b
 }],
 episodeNumber:[(e,me)=>numberCell(e,me.series)],title:[(e,me)=>{const name=raw(link(e.title||'TBA',()=>episodeWindow(e.id)));return e.finaleType?block('labels',name,badge(finales[e.finaleType]||'Finale',e.finaleType==='series'?'bad':'warn')):name}],
 airDateUtc:[e=>dateCell(e.airDateUtc)],runtime:[e=>e.runtime?runtime(e.runtime):''],status:[(e,me)=>episodeState(e,me.downloads.get(e.id))],
 actions:[(e)=>actions(iconButton('Search','Automatic Search',()=>stay('search-title',{id:e.id})),iconButton('Person','Interactive Search',()=>episodeWindow(e.id,'search',true)))]}
const episodeOrder={episodeNumber:e=>e.episodeNumber,title:e=>(e.title||'').toLowerCase(),path:e=>e.episodeFile?.path||'',relativePath:e=>e.episodeFile?.relativePath||'',airDateUtc:e=>e.airDateUtc||'',runtime:e=>e.runtime||0,size:e=>e.episodeFile?.size||0,customFormatScore:e=>e.episodeFile?.customFormatScore||0}
const episodeFixed=['monitored','actions']
function episodeChoice(){const saved=stored('episodes')||{};return {sort:'episodeNumber',down:true,...saved,arranged:arrange(episodeColumns,saved.arranged,episodeFixed)}}
function sortEpisodes(rows,{sort,down}){const by=episodeOrder[sort]||episodeOrder.episodeNumber;return rows.toSorted((a,b)=>(by(a)<by(b)?-1:by(a)>by(b)?1:0)*(down?-1:1)||b.episodeNumber-a.episodeNumber)}
// Which episodes of a series are monitored, by one of upstream's rules.
function monitorEpisodes(list){
 const f=form([['monitor','Monitoring','',[['','No Change'],...monitorChoices],false,{help:' '}]],'Save',async d=>{
  if(!d.monitor)return $('modal').close()
  await callApp('series','POST','seasonpass',{body:{series:list.map(i=>({id:i.id})),monitoringOptions:{monitor:d.monitor}}});await finished('Monitoring of '+(list.length===1?list[0].title:list.length+' series')+' changed')
 }),x=f.elements.monitor,hint=x.parentNode.querySelector('small'),tell=()=>{hint.textContent=monitorChoices.find(c=>c[0]===x.value)?.[2]||''}
 x.addEventListener('change',tell);tell()
 popup('Monitor Episodes',list.length>1?el('p',list.length+' series selected'):'',el('p','Changes which episodes and seasons are monitored now. It does not decide about episodes that are added later.'),asking(f))
}

// The window of one episode, with its details, its history and searching for it.
async function episodeWindow(id,tab='details',searching=false){
 let e,series,file,loading,info
 const load=async()=>{
  e=await callApp('series','GET','episode/'+id)
  const [x,f,queue,more]=await Promise.all([callApp('series','GET','series/'+e.seriesId),e.episodeFileId?callApp('series','GET','episodefile/'+e.episodeFileId):null,downloadsOf([{kind:'series',id}]),api('info',{id})])
  series=x;file=f;loading=queue.get('series:'+id);info=more;e.episodeFile=f;e.hasFile=!!f
 }
 // What changed here also shows on the page behind the window.
 const again=async text=>{await load();show();await render(true);if(text)note(text)}
 const body=block('episodetab')
 const details=()=>{
  const aired=e.airDateUtc&&Date.parse(e.airDateUtc)<Date.now(),card=file?block('filecard',raw(el('p',file.path)),factList([['Size',size(file.size)],['Languages',languagesCell(file)],['Quality',qualityCell(file)],['Release Group',file.releaseGroup],['Custom Formats',file.customFormats?.length?formatsCell(file):''],['Custom Format Score',scoreText(file.customFormatScore,file.customFormats)]]),
   actions(button('Edit Episode File',()=>editFile('series',file,async()=>{await again()})),...file.mediaInfo?[button('Media Info',()=>mediaDetails(file))]:[],button('Preview Rename',()=>previewRenames([id])),button('Delete File',()=>deleteFile('series',file,()=>again('File deleted')),'danger'))):''
  body.replaceChildren(factList([[aired?'Aired':'Airs',e.airDateUtc?moment(e.airDateUtc):'TBA'],['Network',series.network],['Quality Profile',profileName(info.row.target)],['Tags',info.row.tag]]),
   e.overview?raw(el('p',plain(e.overview))):el('p','No episode overview.'),card,actions(button('Quality Profile',()=>assignQuality([id]))))
 }
 const history=async()=>{
  body.replaceChildren(el('p','Loading…'));const list=await historyList('series',{episodeId:id},{path:'history/episode',back:()=>show()})
  if(body.isConnected&&tab==='history')body.replaceChildren(list.node())
 }
 const search=()=>{
  if(searching)return interactiveSearch('series',{episodeId:id},'',(node,wanted)=>{if(wanted){tab='search';show(node)}else body.replaceChildren(node)})
  body.replaceChildren(actions(button('Quick Search',async()=>{$('modal').close();await stay('search-title',{id})}),button('Interactive Search',()=>{searching=true;return search()},'primary')))
 }
 const tabs={details:['Details',details],history:['History',history],search:['Search',search]}
 function show(node){
  const can=series.monitored||e.monitored,on=button(e.monitored?'Monitored':'Unmonitored',async()=>{await callApp('series','PUT','episode/monitor',{body:{episodeIds:[id],monitored:!e.monitored}});await again()},'watch'+(e.monitored?' on':''),'Monitor')
  on.disabled=!can;on.title=can?e.monitored?'Monitored, click to unmonitor':'Unmonitored, click to monitor':'The series is not monitored';on.setAttribute('aria-pressed',String(e.monitored))
  const place=titleLink({kind:'series',id:series.id,title:series.title}),bar=block('tabs',...Object.entries(tabs).map(([key,[name]])=>{const b=button(name,()=>{tab=key;show()},key===tab?'selected':'');b.setAttribute('aria-pressed',String(key===tab));return b}))
  popup(e.title||'TBA',block('labels',raw(place),raw(el('span',episodeNumber(e,series))),on,episodeState(e,loading)),bar,body);widen()
  if(node)body.replaceChildren(node);else return tabs[tab][1]()
 }
 note('Loading…');await load();note();return show()
}
