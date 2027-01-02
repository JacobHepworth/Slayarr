// Activity and Wanted, and what the cells of all lists with films and series have in common.
function iconButton(glyph,label,fn,cls=''){const b=button('',fn,cls,glyph);b.title=b.ariaLabel=label;return b}
// The day in local time, with the exact moment as its title.
function dateCell(text,none=''){
 if(!text)return none
 const d=inZone(new Date(text)),two=n=>String(n).padStart(2,'0'),n=el('span',day([d.getFullYear(),two(d.getMonth()+1),two(d.getDate())].join('-')));n.title=moment(text);return n
}
const scoreText=(score,formats=[])=>score>0?'+'+score:score<0?String(score):formats.length?'+0':''
function scoreCell(x){const n=el('span',scoreText(x.customFormatScore,x.customFormats));n.title=(x.customFormats||[]).map(f=>f.name).join(', ');return n}
function formatsCell(x){return raw(block('labels',...(x.customFormats||[]).map(f=>badge(f.name))))}
function languagesCell(x){return raw(el('span',(x.languages||[]).map(l=>l.name).join(', ')))}
function qualityCell(x,unmet=x.qualityCutoffNotMet){
 const q=x.quality;if(!q)return ''
 const n=raw(badge(q.quality.name,unmet?'blue':'')),r=q.revision||{}
 n.title=q.quality.name+(r.real>0?' [REAL]':'')+(r.version>1?' [PROPER]':'')
 return r.isRepack||r.version>1?raw(block('labels',n,badge(r.isRepack?'Repack':'Proper','blue'))):n
}
function episodeNumber(e,series={}){
 if(series.seriesType==='daily'&&e.airDate)return e.airDate
 return e.seasonNumber+'x'+String(e.episodeNumber).padStart(2,'0')+(series.seriesType==='anime'&&e.absoluteEpisodeNumber?' ('+e.absoluteEpisodeNumber+')':'')
}
function episodeTitle(e,series){return raw(link(e.title||'TBA',()=>episodeWindow(e.id)))}
const episodesOf=x=>x.episodes||(x.episode?[x.episode]:[])
function seasonNumbers(all){
 if(all.length===1)return all[0]?'Season '+all[0]:'Specials'
 return all.at(-1)-all[0]+1===all.length?'Season '+all[0]+'-'+all.at(-1):'Season '+all.join(', ')
}
const sharedCells={
 title:[x=>x.kind==='other'?x.title||x.sourceTitle:x.movie?titleLink({kind:'movie',...x.movie}):x.series?titleLink({kind:'series',...x.series}):x.sourceTitle||x.title,true],
 year:[x=>x.movie?.year||''],
 episode:[x=>{
  const all=episodesOf(x);if(!all.length)return ''
  if(x.isFullSeason&&x.seasons?.length)return seasonNumbers(x.seasons.map(s=>s.seasonNumber))
  return [all[0],...all.length>1?[all.at(-1)]:[]].map(e=>episodeNumber(e,x.series)).join(' - ')
 }],
 episodeTitle:[x=>{
  const all=episodesOf(x);if(all.length<2)return all.length?episodeTitle(all[0],x.series):''
  return link('Multiple Episodes',()=>popup('Episode Titles',table(['Episode','Title'],all,e=>[episodeNumber(e,x.series),episodeTitle(e,x.series)],null)))
 }],
 airDate:[x=>{const all=episodesOf(x).filter(e=>e.airDateUtc);return all.length>1?block('labels',dateCell(all[0].airDateUtc),'-',dateCell(all.at(-1).airDateUtc)):dateCell(all[0]?.airDateUtc)}],
 languages:[languagesCell],quality:[x=>qualityCell(x)],customFormats:[formatsCell],customFormatScore:[scoreCell],
 protocol:[x=>x.protocol?badge({torrent:'torrent',usenet:'usenet'}[x.protocol]||'unknown',x.protocol==='torrent'?'good':x.protocol==='usenet'?'blue':''):''],
 indexer:[x=>x.indexer||'',true],downloadClient:[x=>x.downloadClient||'',true],sourceTitle:[x=>x.sourceTitle||x.title||'',true],size:[x=>x.size?size(x.size):''],outputPath:[x=>x.outputPath||'',true]
}
// What each part calls a column, and which columns show at first. Without a type, the columns of both stand together.
const bothKinds=(all,films,series)=>({'':all,movie:films,series})
const isPending=x=>['delay','downloadClientUnavailable'].includes(x.status)
// The state of a download as a picture, its name, and whether something needs attention.
function queueState(x){
 const failed=x.trackedDownloadStatus==='error',warning=x.trackedDownloadStatus==='warning'
 let glyph='Download',tone='',name='Downloading'
 if(x.status==='paused'){glyph='Pause';name='Paused'}
 if(x.status==='queued'){glyph='Queue';name='Queued'}
 if(x.status==='completed'){
  glyph='Import';name='Downloaded'
  const [more,colour]={importBlocked:['Unable to Import Automatically','warned'],importPending:['Waiting to Import','waits'],importing:['Importing','waits'],failedPending:['Waiting to Process','failed']}[x.trackedDownloadState]||[]
  if(more){name+=' - '+more;tone=colour}
 }
 if(warning)tone='warned'
 if(x.status==='delay'){glyph='History';name='Pending'}
 if(x.status==='downloadClientUnavailable'){glyph='History';tone='warned';name='Pending - Download client is unavailable'}
 if(x.status==='failed'){tone='failed';name='Download Failed'}
 if(x.status==='warning'){tone='warned';name='Download warning: '+(x.errorMessage||'check download client for more details')}
 if(failed){tone='failed';name=x.status==='completed'?'Import Failed: '+x.title:'Download Failed'}
 return {glyph,tone,name}
}
// The details beside a picture, as upstream shows them: under the pointer, or with a click until the next one elsewhere.
let details
function closeDetails(){clearTimeout(details?.timer);details?.box.remove();details=undefined}
document.addEventListener('pointerdown',e=>{if(details&&!details.box.contains(e.target)&&!details.anchor.contains(e.target))closeDetails()})
document.addEventListener('keydown',e=>{if(e.key==='Escape')closeDetails()})
function withDetails(anchor,title,fill){
 const open=pinned=>{
  if(details?.anchor===anchor){clearTimeout(details.timer);details.pinned||=pinned;return}
  closeDetails()
  const box=block('details',el('strong',title),...fill());box.popover='manual';box.role='tooltip'
  details={anchor,box,pinned};anchor.after(box);box.showPopover()
  // Beside the picture, or below it where the window is too narrow.
  const at=anchor.getBoundingClientRect(),own=box.getBoundingClientRect(),fits=at.right+8+own.width<=innerWidth-8
  box.style.left=Math.max(8,fits?at.right+8:Math.min(at.left,innerWidth-own.width-8))+'px'
  box.style.top=Math.max(8,Math.min(fits?at.top-8:at.bottom+6,innerHeight-own.height-8))+'px'
  box.onpointerenter=()=>clearTimeout(details?.timer);box.onpointerleave=leave
 }
 // The pointer has a moment to reach the details, so that their text can be selected.
 const leave=()=>{if(details?.anchor===anchor&&!details.pinned){clearTimeout(details.timer);details.timer=setTimeout(closeDetails,150)}}
 anchor.title=''
 anchor.addEventListener('pointerenter',e=>{if(e.pointerType==='mouse')open(false)});anchor.addEventListener('pointerleave',leave)
 anchor.onclick=()=>{if(details?.anchor===anchor&&details.pinned)closeDetails();else open(true)}
 return anchor
}
// What the client says about a download, and why it is not imported.
function stateReasons(x,name){
 const said=x.errorMessage&&!name.includes(x.errorMessage)?[raw(el('p',x.errorMessage))]:[]
 if(!['warning','error'].includes(x.trackedDownloadStatus))return {said,told:[]}
 return {said,told:(x.statusMessages||[]).map(m=>{const list=el('ul');list.append(...(m.messages||[]).map(t=>el('li',t)));return block('',raw(el('span',m.title)),list)})}
}
function stateCell(x){
 const {glyph,tone,name}=queueState(x)
 const b=withDetails(iconButton(glyph,name,()=>{},'state '+tone),name,()=>{
  const {said,told}=stateReasons(x,name)
  return told.length?[...said,...told]:[raw(el('p',x.title)),...said]
 })
 return x.hung?block('labels',b,badge('Hung, replacing recommended','bad')):b
}
function timeLeft(x){
 if(isPending(x)){const n=el('span','Until '+when(x.estimatedCompletionTime));n.title=(x.status==='delay'?'Delaying download until ':'Retrying download on ')+when(x.estimatedCompletionTime);return n}
 const left=x.timeLeft??x.timeleft
 if(!left||['completed','failed'].includes(x.status))return '-'
 const n=el('span',left.replace(/^(\d+)\./,'$1d '));n.title=size(x.sizeLeft??x.sizeleft??0)+' / '+size(x.size);return n
}
function progressCell(x){
 const share=x.size?100-100*(x.sizeLeft??x.sizeleft??0)/x.size:0
 if(!share)return ''
 const n=block('episodeprogress',meter(share,100));n.title=n.ariaLabel=share.toFixed(1)+'%';return n
}
const queueColumns=(()=>{
 const base={status:'Status',title:'Title',year:'Year',episode:'Episode',episodeTitle:'Episode Title',airDate:'Episode Air Date',languages:'Languages',quality:'Quality',customFormats:'Formats',customFormatScore:'Custom Format Score',protocol:'Protocol',indexer:'Indexer',downloadClient:'Download Client',sourceTitle:'Release Title',size:'Size',outputPath:'Output Path',estimatedCompletionTime:'Time Left',added:'Added',progress:'Progress',actions:'Actions'}
 const plain=['customFormats','customFormatScore','outputPath','actions']
 const pick=(keys,shown,names={})=>keys.split(' ').map(k=>column(k,names[k]||base[k],shown.split(' ').includes(k),!plain.includes(k)))
 const rest='protocol indexer downloadClient'
 return bothKinds(
  pick('status title year episode episodeTitle airDate languages quality customFormats customFormatScore '+rest+' sourceTitle size outputPath estimatedCompletionTime added progress actions','status title year episode episodeTitle languages quality customFormats estimatedCompletionTime progress actions'),
  pick('status title year languages quality customFormats customFormatScore '+rest+' size sourceTitle outputPath estimatedCompletionTime added progress actions','status title year languages quality customFormats estimatedCompletionTime progress actions',{title:'Movie'}),
  pick('status title episode episodeTitle airDate languages quality customFormats customFormatScore '+rest+' sourceTitle size outputPath estimatedCompletionTime added progress actions','status title episode episodeTitle quality customFormats estimatedCompletionTime progress actions',{title:'Series'}))
})()
// How downloads leave the queue. Radarr starts with its usual choices each time, Sonarr with the last ones.
function removeDownloads(list,rows,{single,...preset}={}){
 const many=rows.length>1,pending=rows.every(isPending),relabel=rows.every(x=>x.downloadClientHasPostImportCategory),lasting=rows.every(x=>x.kind==='series')
 const last=lasting?lastChoices('queue-removal'):{}
 const ways=[['removeFromClient','Remove from Download Client',many?'Removes the downloads and their files from the download client':'Removes the download and its files from the download client'],
  ['changeCategory','Change Category','Moves '+(many?'the downloads':'the download')+' to the category after import that the client has in Settings',!relabel],
  ['ignore',many?'Ignore Downloads':'Ignore Download','Slayarr no longer follows '+(many?'these downloads':'this download')+'. The client keeps '+(many?'them.':'it.')]]
 const blocks=[['doNotBlocklist','Do not Blocklist','The release may be found again'],
  ['blocklistAndSearch','Blocklist and Search','Then searches for a replacement',pending],
  ['blocklistOnly','Blocklist Only','Without a search for a replacement']]
 const wanted={removalMethod:'removeFromClient',blocklistMethod:'doNotBlocklist',...last,...preset}
 const usable=(name,all)=>{const found=all.find(o=>o[0]===wanted[name]);return found&&!found[3]?found[0]:all[0][0]}
 const fields=[...pending?[]:[['removalMethod','Removal Method',usable('removalMethod',ways),ways.map(o=>o.slice(0,2)),false,{warn:'Remove from Download Client also deletes the files of the download.'}]],
  ['blocklistMethod',many?'Blocklist Releases':'Blocklist Release',usable('blocklistMethod',blocks),blocks.map(o=>o.slice(0,2)),false,{help:'A blocked release is not grabbed again by RSS Sync or an automatic search.'}]]
 const f=form(fields,'Remove',async d=>{const done=await list.act('queue-remove',d,rows);$('modal').close();note(done.problem,!!done.problem)})
 for(const [name,all] of [['removalMethod',ways],['blocklistMethod',blocks]]){
  const x=f.elements[name];if(!x)continue
  const hint=el('small'),tell=()=>{hint.textContent=all.find(o=>o[0]===x.value)[2]}
  for(const o of x.options)o.disabled=!!all.find(a=>a[0]===o.value)[3]
  x.addEventListener('change',()=>{tell();if(lasting)keepLast('queue-removal',{[name]:x.value})});x.after(hint);tell()
 }
 popup(single?'Remove - '+rows[0].title:many?'Remove Selected Items':'Remove Selected Item',el('p',single?'Remove “'+rows[0].title+'” from the queue?':'Remove '+rows.length+(many?' items':' item')+' from the queue?'),f)
}
// Everything else that can be done with a download.
async function downloadActions(x,list){
 const [[entry],{clients}]=await Promise.all([api('queue-page',{before:x.job+1}),api('options')]),nodes=[]
 const set=state=>change('state',{state,id:x.job})
 if(entry?.id!==x.job)throw Error('This download has left the queue')
 if(x.hung)nodes.push(button('Block and replace',()=>removeDownloads(list,[x],{single:true,removalMethod:'removeFromClient',blocklistMethod:'blocklistAndSearch'}),'primary'))
 if(x.status==='completed')nodes.push(button('Import',()=>importDownloads([x])))
 if(entry.remote)nodes.push(button('Status',()=>change('progress',{id:x.job})))
 if(!x.sent&&x.state==='Queued')nodes.push(button('Send',()=>popup('Send release',raw(el('p',x.title)),form([['client','Download client',clients[0]?.key||'',clients.map(c=>[c.key,c.name])]],'Send',d=>change('client',{...d,id:x.job}))),'primary'))
 if(entry.url){const a=el('a','Open','button');a.href=entry.url;a.target='_blank';a.rel='noreferrer';nodes.push(a)}
 if(x.sent&&x.state==='Queued')nodes.push(button('Clear receipt',()=>{if(confirm('Check the client for this job first. Clearing the receipt allows resubmission.'))return change('forget',{id:x.job})}))
 if(x.state==='Queued')nodes.push(button('Complete',()=>set('Completed')))
 else nodes.push(button('Requeue',()=>set('Queued')))
 popup(x.title,entry.message?el('p',entry.message):'',actions(...nodes))
}
// A click on a download shows its details. The page of its title is a step further.
function downloadDetails(x){
 const {name}=queueState(x),{said,told}=stateReasons(x,name),own=x.movie?{kind:'movie',...x.movie}:x.series&&{kind:'series',...x.series},left=timeLeft(x)
 const open=own&&titleLink(own,x.movie?'Open Movie':'Open Series');if(open)open.className='button'
 popup('Details',factList([['Release Title',x.title],['Status',el('span',name)],['Message',said.length||told.length?block('',...said,...told):''],[x.movie?'Movie':'Series',own?.title],['Episode',sharedCells.episode[0](x)],
  ['Quality',qualityCell(x)],['Languages',(x.languages||[]).map(l=>l.name).join(', ')],['Formats',x.customFormats?.length?formatsCell(x):''],['Size',x.size?size(x.size):''],['Progress',progressCell(x)],['Time Left',left==='-'?'':left],
  ['Protocol',x.protocol],['Indexer',x.indexer],['Download Client',x.downloadClient],['Output Path',x.outputPath],['Added',dateCell(x.added)]]),actions(...open?[open]:[],button('Close',()=>$('modal').close())))
}
// With Ctrl or the middle button, the title still opens its own page.
function downloadTitle(x){
 const own=x.movie?{kind:'movie',...x.movie}:x.series&&{kind:'series',...x.series},a=raw(link(own?.title||x.title,()=>downloadDetails(x)))
 if(own)a.href=titleLink(own).href
 return a
}
function queuePage(gen){
 const pending=x=>x.status==='delay',done=x=>x.status==='completed'&&!!x.downloadId
 return joinedList(gen,{
  list:'queue',columns:queueColumns,usual:{'':{sort:'timeLeft'},series:{down:true}},
  opens:downloadDetails,cells:{...sharedCells,title:[downloadTitle],status:[stateCell],estimatedCompletionTime:[timeLeft],added:[x=>dateCell(x.added)],progress:[progressCell],actions:[(x,list)=>actions(
   ...x.status==='completed'&&x.trackedDownloadStatus==='warning'?[iconButton('Person','Import',()=>importDownloads([x]))]:[],
   ...isPending(x)?[iconButton('Download','Grab',()=>list.act('queue-grab',{},[x]))]:[],
   ...x.job?[iconButton('More','More',()=>downloadActions(x,list))]:[],iconButton('Delete','Remove',()=>removeDownloads(list,[x],{single:true})))]},
  filters:[['all','All',[]],['known','Exclude Unknown Items',{known:true}]],fields:['titles','quality','languages','protocol','status'],
  tools:[['Refresh','Refresh',async list=>{await api('sync');await list.load(true)},'always'],['Download','Grab Selected',list=>list.act('queue-grab',{},list.chosen().filter(isPending)),pending],['Delete','Remove Selected',list=>removeDownloads(list,list.chosen())],['Person','Import Selected',list=>importDownloads(list.chosen().filter(done)),done]],
  nothing:['Queue is empty','Releases that are grabbed appear here until they are imported.']
 })
}
// A window or part of one that lists facts by name. Those without a value are left out.
function factList(rows){
 const list=el('dl');for(const [name,value] of rows)if(value!==undefined&&value!==null&&value!==''){const at=raw(el('dd'));at.append(value);list.append(el('dt',name),at)}
 return list
}
// How old a release was, as upstream shows it: days, then hours, then minutes.
function ageText(days,hours,minutes){
 const [n,unit]=Number(days)>=2?[Number(days),'days']:Number(hours)>=2?[Number(hours),'hours']:[Number(minutes)||0,'minutes']
 return (unit==='days'?Math.round(n):n.toFixed(1))+' '+unit
}
// What each event is called, its picture, and its colour.
const eventKinds={
 grabbed:['Grabbed','Download'],seriesFolderImported:['Imported from the series folder','Library'],downloadFolderImported:['Imported','Import'],downloadFailed:['Download Failed','Download','failed'],
 movieFileDeleted:['File Deleted','Delete'],episodeFileDeleted:['File Deleted','Delete'],movieFileRenamed:['File Renamed','Edit'],episodeFileRenamed:['File Renamed','Edit'],downloadIgnored:['Download Ignored','Ignore']
}
const gone=x=>/FileDeleted$/.test(x.eventType)&&x.data?.reason==='MissingFromDisk'
function eventCell(x){
 const [name,glyph,tone='']=eventKinds[x.eventType]||['Unknown','Info'],d=x.data||{},box=el('span','','state '+tone),client=d.downloadClientName||d.downloadClient
 box.append(icon(gone(x)?'Wanted':glyph));box.role='img'
 box.title=box.ariaLabel=gone(x)?'File missing from disk':x.eventType==='grabbed'&&client?'Grabbed from '+(d.indexer||'an unknown indexer')+' and sent to '+client:name
 return box
}
function eventFacts(x){
 const d=x.data||{},score=Number(d.customFormatScore)?scoreText(Number(d.customFormatScore)):'',named=[['Name',x.sourceTitle]],grab=['Grab ID',x.downloadId],large=d.size&&Number(d.size)?size(Number(d.size)):''
 if(x.eventType==='grabbed')return [...named,['Indexer',d.indexer],['Release Group',d.releaseGroup],['Custom Format Score',score],['Matched By',d.movieMatchType||d.seriesMatchType],
  ['Release Source',({Unknown:'Unknown',Rss:'RSS',Search:'Search',UserInvokedSearch:'Search started by a person',InteractiveSearch:'Interactive Search',ReleasePush:'Release Push'})[d.releaseSource]],
  ['Info Address',d.nzbInfoUrl&&webLink(d.nzbInfoUrl)],['Download Client',d.downloadClientName||d.downloadClient],grab,['Age When Grabbed',d.age||d.ageHours||d.ageMinutes?ageText(d.age,d.ageHours,d.ageMinutes):''],['Published',d.publishedDate&&moment(d.publishedDate)],['Size',large]]
 if(x.eventType==='downloadFailed')return [...named,grab,['Indexer',d.indexer],['Message',d.message],['Source',d.source]]
 if(x.eventType==='downloadFolderImported')return [...named,['Source',d.droppedPath],['Imported To',d.importedPath],['Custom Format Score',score],['File Size',large]]
 if(/FileDeleted$/.test(x.eventType))return [...named,['Reason',({Manual:'Deleted by a person in Slayarr or through its API',MissingFromDisk:'The file was no longer on the disk, so Slayarr forgot it',Upgrade:'Deleted to make way for an upgrade'})[d.reason]],['Custom Format Score',score],['File Size',large]]
 if(/FileRenamed$/.test(x.eventType))return [['Source Path',d.sourcePath],['Source Relative Path',d.sourceRelativePath],['Destination Path',d.path],['Destination Relative Path',d.relativePath]]
 if(x.eventType==='downloadIgnored')return [...named,grab,['Message',d.message]]
 return named
}
function webLink(address){
 if(!/^https?:\/\//i.test(address))return address
 const a=el('a',address);a.href=address;a.target='_blank';a.rel='noopener noreferrer';return a
}
// Puts a finished or blocked download back in the queue, which only Slayarr can do.
const requeue=(x,list)=>button('Requeue',async()=>{await api('state',{state:'Queued',id:x.job});$('modal').close();await list.load();note('The release is in the queue again')})
function eventDetails(x,list){
 const failed=button('Mark as Failed',async()=>{const done=await list.act('history-failed',{},[x]);$('modal').close();note(done.problem,!!done.problem)},'danger')
 popup(eventKinds[x.eventType]?.[0]||'Unknown',factList(eventFacts(x)),actions(...x.job&&x.eventType==='downloadFolderImported'?[requeue(x,list)]:[],...x.eventType==='grabbed'&&x.kind!=='other'?[failed]:[],button('Close',()=>$('modal').close())))
}
// The columns `keys`, of which those in `shown` show at first, and those in `sorts` sort the list.
function columnsOf(names,sorts,keys,shown,own={}){
 return keys.split(' ').map(k=>column(k,own[k]||names[k],shown.split(' ').includes(k),sorts.split(' ').includes(k)))
}
const historyColumns=(()=>{
 const of=columnsOf.bind(null,{event:'Event Type',title:'Title',year:'Year',episode:'Episode',episodeTitle:'Episode Title',languages:'Languages',quality:'Quality',customFormats:'Formats',date:'Date',downloadClient:'Download Client',indexer:'Indexer',releaseGroup:'Release Group',sourceTitle:'Source Title',customFormatScore:'Custom Format Score',details:'Details'},'title languages quality date')
 const rest='languages quality customFormats date downloadClient indexer releaseGroup sourceTitle customFormatScore details'
 return bothKinds(of('event title year episode episodeTitle '+rest,'event title year episode episodeTitle quality customFormats date details'),
  of('event title '+rest,'event title languages quality customFormats date details',{title:'Movie'}),
  of('event title episode episodeTitle '+rest,'event title episode episodeTitle quality customFormats date details',{title:'Series'}))
})()
function historyPage(gen){
 const said=key=>[x=>x.data?.[key]||'',true]
 return joinedList(gen,{
  list:'history',columns:historyColumns,usual:{'':{sort:'date',down:true}},fixed:['event','details'],
  cells:{...sharedCells,event:[eventCell],date:[x=>dateCell(x.date)],downloadClient:[x=>x.data?.downloadClientName||x.data?.downloadClient||'',true],indexer:said('indexer'),releaseGroup:said('releaseGroup'),details:[(x,list)=>iconButton('Info','Details',()=>eventDetails(x,list))]},
  filters:[['all','All',[]],...historyEvents.map(([key,name])=>[key,name,{event:[key]}])],fields:['event','titles','quality','languages'],
  tools:[['Refresh','Refresh',list=>list.load(true),'always']],selects:false,
  nothing:['No history','Grabbed, imported, failed, deleted, renamed and ignored releases appear here.']
 })
}
const blocklistColumns=(()=>{
 const of=columnsOf.bind(null,{title:'Title',sourceTitle:'Source Title',languages:'Languages',quality:'Quality',customFormats:'Formats',date:'Date',indexer:'Indexer',actions:'Actions'},'title sourceTitle languages quality date indexer','title sourceTitle languages quality customFormats date indexer actions')
 const shown='title sourceTitle quality customFormats date actions'
 return bothKinds(of(shown),of(shown+' languages',{title:'Movie Title'}),of(shown,{title:'Series Title'}))
})()
function blocklistDetails(x,list){
 popup('Details',factList([['Name',x.sourceTitle],['Protocol',x.protocol],['Indexer',x.indexer],['Message',x.message],['Source',x.source]]),actions(...x.job?[requeue(x,list)]:[],button('Close',()=>$('modal').close())))
}
function blocklistPage(gen){
 const what=list=>({movie:' of all movies',series:' of all series'})[list.kind]||''
 return joinedList(gen,{
  list:'blocklist',columns:blocklistColumns,usual:{'':{sort:'date',down:true}},fixed:['actions'],
  cells:{...sharedCells,date:[x=>dateCell(x.date)],actions:[(x,list)=>actions(iconButton('Info','Details',()=>blocklistDetails(x,list)),iconButton('Delete','Remove from Blocklist',()=>list.act('blocklist-remove',{},[x])))]},
  filters:[['all','All',[]]],fields:['titles','protocol'],
  tools:[['Refresh','Refresh',list=>list.load(true),'always'],
   ['Delete','Remove Selected',list=>{if(confirm('Remove the selected releases from the blocklist? They may then be grabbed again.'))return list.act('blocklist-remove')}],
   ['Ignore','Clear',async list=>{if(confirm('Remove every release'+what(list)+' from the blocklist? They may then be grabbed again.')){await api('act',{action:'blocklist-clear',kind:list.kind});await list.load()}},'rows']],
  nothing:['The blocklist is empty','Releases that failed or that you blocked appear here.']
 })
}
// What Sonarr also shows of the file of an episode.
const inWantedFile=['audioInfo','videoCodec','videoDynamicRangeType','audioLanguages','subtitleLanguages']
const wantedColumns=(()=>{
 const names={title:'Title',year:'Year',episode:'Episode',episodeTitle:'Episode Title',airDate:'Air Date',inCinemas:'In Cinemas',digitalRelease:'Digital Release',physicalRelease:'Physical Release',lastSearched:'Last Searched',languages:'Languages',audioInfo:'Audio Info',videoCodec:'Video Codec',videoDynamicRangeType:'Video Dynamic Range',audioLanguages:'Audio Languages',subtitleLanguages:'Subtitle Languages',quality:'Quality',status:'Status',actions:'Actions'}
 const of=columnsOf.bind(null,names,'title year airDate inCinemas digitalRelease physicalRelease lastSearched quality'),dates='inCinemas digitalRelease physicalRelease '
 const list=(file,parts=file)=>bothKinds(of('title year episode episodeTitle airDate '+dates+'lastSearched '+parts+'status actions','title year episode episodeTitle airDate quality status actions'),
  of('title year '+dates+(file?'languages ':'')+'lastSearched status actions','title year status actions',{title:'Movie Title'}),
  of('title episode episodeTitle airDate lastSearched '+parts+'status actions','title episode episodeTitle airDate quality status actions',{title:'Series Title'}))
 return {missing:list(''),cutoff:list('languages quality ','languages quality '+inWantedFile.join(' ')+' ')}
})()
// What is there of a wanted title: its download, its file, or why there is none.
function wantedState(x,list){
 const loading=list.beside.get(x.kind+':'+x.id)
 if(loading)return isPending(loading)||!loading.size?stateCell(loading):progressCell({...loading,size:loading.size,sizeLeft:Math.min(loading.sizeLeft??loading.sizeleft??0,loading.size*.999)})
 return x.kind==='movie'?filmState(x):!x.monitored&&!x.hasFile?badge('Unmonitored'):episodeState(x)
}
const episodeName=(e,series)=>series.title+' S'+String(e.seasonNumber).padStart(2,'0')+'E'+String(e.episodeNumber).padStart(2,'0')
// The downloads of these titles, by type and number.
async function downloadsOf(rows){
 const found=new Map()
 await Promise.all([['movie','movieIds'],['series','episodeIds']].map(async([kind,key])=>{
  const ids=rows.filter(x=>x.kind===kind).map(x=>x.id);if(!ids.length)return
  for(const d of await api('call',{kind,method:'GET',path:'queue/details',query:key+'='+ids.join()}))for(const id of kind==='movie'?[d.movieId]:d.episodeIds||[d.episodeId])found.set(kind+':'+id,d)
 }))
 return found
}
function wantedPage(gen){
 const missing=page==='Missing',list=missing?'missing':'cutoff',as=x=>x.kind==='movie'?{kind:'movie',movie:x}:{kind:'series',series:x.series,episode:x},file=x=>x.movieFile||x.episodeFile||{}
 const same=key=>[x=>sharedCells[key][0](as(x)),sharedCells[key][1]],shown=list=>[list.terms().monitored].flat()[0]!==false
 const search=async(list,rows)=>{const done=await list.act('wanted-search',{},rows);if(!done.problem)note('Search started')}
 const searchAll=list=>popup('Search '+({movie:'Movies',series:'Series'}[list.kind]||'All'),el('p','Search for all '+list.total+(missing?' missing titles?':' titles that have not met their cutoff?')),el('p','Once started, this can only be stopped by restarting Slayarr or turning off all indexers.'),
  actions(button('Search',async()=>{await api('act',{action:'wanted-search-all',list:list.list,kind:list.kind,filters:JSON.stringify(list.terms())});$('modal').close();note('Search started')},'primary'),button('Cancel',()=>$('modal').close())))
 return joinedList(gen,{
  list,columns:wantedColumns[list],usual:{'':{filter:'monitored'},series:{sort:'airDate',down:true}},beside:downloadsOf,
  cells:{title:same('title'),year:same('year'),episode:same('episode'),episodeTitle:same('episodeTitle'),airDate:same('airDate'),...Object.fromEntries(['inCinemas','digitalRelease','physicalRelease'].map(k=>[k,[x=>dateCell(x[k])]])),
   lastSearched:[x=>dateCell(x.lastSearchTime)],languages:[x=>languagesCell(file(x))],quality:[x=>qualityCell(file(x))],...Object.fromEntries(inWantedFile.map(k=>[k,[x=>fileParts[k](file(x))]])),status:[wantedState],
   actions:[(x,list)=>actions(iconButton('Search','Automatic Search',()=>search(list,[x])),iconButton('Person','Interactive Search',()=>searchTitle({kind:x.kind,id:x.id,title:x.kind==='movie'?x.title:episodeName(x,x.series)})))]},
  filters:[['monitored','Monitored',{monitored:true}],['unmonitored','Unmonitored',{monitored:false}],...missing?[['excludeSpecials','Exclude Specials',{specials:false}]]:[]],
  fields:kind=>['monitored',...missing&&kind!=='movie'?['specials']:[],'titles','profiles',...kind!=='movie'?['seriesType']:[],'tags',...missing?[]:['quality']],
  tools:[['Search',list=>list.chosen().length?'Search Selected':'Search All',list=>list.chosen().length?search(list,list.chosen()):searchAll(list),'rows'],
   ['Monitor',list=>shown(list)?'Unmonitor Selected':'Monitor Selected',list=>list.act(shown(list)?'wanted-unmonitor':'wanted-monitor')],
   ...missing?[['Import','Manual Import',()=>go('Manual Import'),'always']]:[]],
  nothing:missing?['No missing items','Monitored titles without a file appear here.']:['No cutoff unmet items','Monitored titles whose file can still be upgraded appear here.']
 })
}
