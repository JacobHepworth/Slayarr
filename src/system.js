// System: Status, Tasks, Backup, Updates, Events and Log Files.
// How long something took or lasts, as 01:02:03 with the days in front.
function timeSpan(ms){
 const s=Math.max(0,Math.floor(ms/1000)),two=n=>String(n).padStart(2,'0'),days=Math.floor(s/86400)
 return (days?days+'d ':'')+[Math.floor(s/3600)%24,Math.floor(s/60)%60,s%60].map(two).join(':')
}
// The page that solves a problem, as [page, name of the link, its query, its type].
function solvedAt({id,source,only}){
 const at=[[/^ImportList/,'Import Lists','Import List Settings'],[/^Indexer/,'Indexers','Indexer Settings'],[/^(DownloadClient|ImportMechanism|RemotePathMapping)/,'Download Clients','Download Client Settings'],
  [/^Notification/,'Connect','Connect Settings'],[/^(ApiKey|Proxy)/,'General','General Settings'],[/^(NamingConfig|Mount)/,'Media Management','Media Management Settings'],
  [/^MovieCollection/,'Collections'],[/^Update/,'Updates'],[/^(Metadata|TMDB)$/,'Metadata Source'],[/^Commands$/,'Tasks'],[/^Downloads$/,'Queue']].find(([name])=>name.test(source))
 if(at)return [at[1],at[2]||at[1]]
 // A folder that lost its titles is a matter of the titles. Any other needs its settings.
 if(/^RootFolder/.test(source))return id>1000?['Media Management','Media Management Settings']:['Bulk Edit','Movie and Series Editor']
 if(/^Removed/.test(source))return ['Library',only==='series'?'Series':'Movies','',only]
 return {3:['Queue','Queue'],4:['Library','Series','','series']}[id]
}
const problemMarks={error:['failed','Error'],warning:['warned','Warning'],notice:['waits','Notice']}
function outside(text,address,cls=''){const a=el('a',text,cls);a.href=address;a.target='_blank';a.rel='noopener noreferrer';return a}
// Puts every problem in a table, with its help, the page that solves it, and the test that shows whether it is solved.
function problemTable(rows){
 return table(['','Message','Actions'],rows,x=>{
  const [cls,name]=problemMarks[x.type]||problemMarks.warning,mark=el('span','','state '+cls),place=solvedAt(x),more=[]
  mark.append(icon('Warn'));mark.role='img';mark.title=mark.ariaLabel=name
  if(x.wikiUrl){const a=outside('',x.wikiUrl,'button');a.append(icon('Library'));a.title=a.ariaLabel='Read the Wiki for '+x.message;more.push(a)}
  if(place)more.push(iconButton({Collections:'Library','Bulk Edit':'Library',Library:'Library',Updates:'Refresh',Tasks:'Activity',Queue:'Queue'}[place[0]]||'Settings',place[1],()=>go(place[0],place[2],place[3])))
  if(/^Indexer(LongTerm)?StatusCheck$/.test(x.source))more.push(iconButton('Check','Test All Indexers',async()=>testIndexers(await api('indexer-rows'))))
  if(/^DownloadClient(Status)?Check$/.test(x.source))more.push(iconButton('Check','Test All Clients',async()=>testClients((await api('options')).clients,()=>api('look-health'))))
  return [mark,block('labels',el('span',x.message),x.only?badge(x.only==='series'?'Series':'Movies'):''),actions(...more)]
 },null)
}
async function statusPage(gen){
 const [[v],disks,problems,...both]=await Promise.all([api('health'),api('disk'),api('health-issues'),...['movie','series'].map(k=>callApp(k,'GET','system/status'))]),[s]=both;if(gen!==seq)return
 countProblems(problems)
 const many=(n,one)=>n+' '+one+(n===1?'':'s'),up=el('span'),began=new Date(s.startTime),show=n=>$('panel').append(n)
 tool('Refresh','Refresh',render)
 show(el('h1','Status'));show(el('h2','Health'))
 if(problems.length){show(problemTable(problems));show(block('hint',el('p','The book opens help for a problem. The log files often say more about its cause.'),link('Log Files',()=>go('Log Files'))))}
 else show(el('p','No issues with your configuration'))
 show(el('h2','Disk Space'))
 show(disks.length?table(['Location','Free Space','Total Space',''],disks,d=>{
  const used=d.totalSpace?100-d.freeSpace/d.totalSpace*100:0,bar=meter(used,100);bar.className='meter disk'+(used>90?' bad':used>80?' warn':'')
  bar.role='meter';bar.ariaLabel=used.toFixed(0)+'% used';bar.title=used.toFixed(1)+'% used';for(const [k,n] of [['now',Math.floor(used)],['min',0],['max',100]])bar.setAttribute('aria-value'+k,n)
  return [raw(el('span',d.path+(d.label&&d.label!==d.path?' ('+d.label+')':''))),size(d.freeSpace),size(d.totalSpace),bar]
 },null):el('p','No root folder can be read.'))
 up.title=exactTime(s.startTime);everySecond(gen,()=>{up.textContent=timeSpan(Date.now()-began)})
 show(el('h2','About'))
 show(factList([['Version',v.version],['Docker','Yes'],['Database','SQLite '+v.database],['Database Migration',String(s.migrationVersion)],['AppData Directory',s.appData],['Startup Directory',s.startupPath],['Mode',wordsOf(s.mode)],['Uptime',up],
  ['Journal Mode',v.journal],['Database Check',v.check],['Scheduler',v.enabled?'Enabled':'Off'],['Last scheduled run',v.last.startsWith('1970')?'Never':when(v.last)],['Library',[many(v.movies,'movie'),many(v.episodes,'episode'),v.missing+' missing',v.queued+' queued'].join(', ')]]))
 show(el('h2','More Info'));const wikis=['radarr','sonarr'].map(a=>'wiki.servarr.com/'+a)
 show(factList([['Wiki',block('sites',...wikis.map(w=>outside(w,'https://'+w)))],['API',both.map((x,n)=>['Radarr ','Sonarr '][n]+x.version).join(', ')]]))
}

// Tasks
// How long something is, in the words a person would use.
function roughly(ms){
 const s=Math.abs(ms)/1000,n=unit=>Math.round(s/unit),some=(unit,name)=>n(unit)+' '+name
 if(s<45)return 'a few seconds'
 if(s<90)return 'a minute'
 if(s<2700)return some(60,'minutes')
 if(s<5400)return 'an hour'
 if(s<79200)return some(3600,'hours')
 if(s<129600)return 'a day'
 if(s<2246400)return some(86400,'days')
 if(s<3888000)return 'a month'
 if(s<27648000)return some(2629800,'months')
 return s<47304000?'a year':Math.max(2,n(31557600))+' years'
}
// Runs `step` every second for as long as the page isn't drawn again.
function everySecond(gen,step){step();const clock=setInterval(()=>gen===seq?step():clearInterval(clock),1000)}
// How long ago a moment was, or how far away it is, with the exact time as its title. `all` collects what goes on changing.
function agoCell(text,all){
 if(!text)return '-'
 const at=localTime(text),n=el('span');n.title=exactTime(text)
 const show=()=>{const away=new Date(/Z$/.test(text)?text:text.replace(' ','T')+'Z')-Date.now();n.textContent=away>0?'in '+roughly(away):roughly(away)+' ago'}
 if(prefs.look.showRelativeDates){show();all.push(show)}else n.textContent=formatDate(at,prefs.look.shortDateFormat)
 return raw(n)
}
const runningCommand=x=>['queued','started'].includes(x.status)
// The steps of a cycle: name, route and whether it is switched on. Some can only run within it, or have a page of their own.
const cycleSteps=o=>[['Client sync','sync',true],['Import lists','lists',true],['TMDB refresh','tmdb-due',o.metadata],['Scene numbering','scene',o.xem],['Definition updates','update-definitions',o.definition_updates],['Rescan media','scan',true],['Inbox import','automatic',o.auto],
 ['RSS Sync','poll',true],['Wanted search','wanted',Number(o.backlog)>0],['Delayed releases','delayed',true],['Send to clients','dispatch',o.dispatch],['Notifications','notify',true]]
function commandName(x){
 const names=x.titles||[],n=el('span',x.commandName+(names.length?' - '+(names.length>11?names.slice(0,10).join(', ')+' and '+(names.length-10)+' more':names.join(', ')):'')+(x.body?.seasonNumber?' Season '+x.body.seasonNumber:''))
 if(names.length>11)n.title=names.join(', ')
 const from=x.clientUserAgent&&raw(el('small','From: '+x.clientUserAgent));if(from)from.title='The app that asked for this'
 return block('labels',raw(n),x.priority==='normal'?'':badge(wordsOf(x.priority)+' priority'),from||'')
}
async function tasksPage(gen){
 const [cfg,o,jobs,snap,films,series]=await Promise.all([api('settings'),api('options'),api('commands'),api('dashboard'),...['movie','series'].map(k=>callApp(k,'GET','system/task'))]);if(gen!==seq)return
 const show=n=>$('panel').append(n),moving=[],updates=/^Application/
 // What both apps do is one task here.
 const tasks=[...films.map(x=>({...x,kind:'movie'})),...series.filter(x=>!updates.test(x.taskName)&&!films.some(f=>f.taskName===x.taskName)).map(x=>({...x,kind:'series'}))].sort((a,b)=>a.name<b.name?-1:1)
 tool('Refresh','Refresh',render)
 tool('Activity',cfg.enabled?'Disable Schedule':'Enable Schedule',()=>change('schedule'))
 tool('Refresh','Run Full Cycle',()=>{if(o.dispatch&&!confirm('Run the cycle and submit eligible matches to clients?'))return;return change('run')})
 tool('Add','Run Command',()=>popup('Queue command',form([['title','Task','CheckHealth',[['CheckHealth','Check database'],['Backup','Back up database'],['RescanFolders','Scan media'],['RssSync','RSS sync'],['MissingSearch','Wanted search'],['RefreshMonitoredDownloads','Sync clients'],['RefreshMetadata','Refresh due TMDB titles'],['ImportListSync','Sync due list']]],['priority','Priority','normal',['high','normal','low']]],'Queue',d=>change('command',d))))
 tool('Settings','Configure',()=>go('Settings'))
 show(el('h1','Tasks'));show(el('h2','Scheduled'))
 show(el('p',cfg.enabled?'A full cycle runs every '+(o.interval||30)+' minutes and does what is due.':'The schedule is off. Only the recycle bin and old records are still tidied up.'))
 show(table(['Name','Interval','Last Execution','Last Duration','Next Execution',''],tasks,x=>{
  const job=jobs.find(c=>c.name===x.taskName&&runningCommand(c)),off=!x.interval,due=!off&&new Date(x.nextExecution)<=Date.now()
  const start=iconButton('Refresh','Run '+x.name+' now',async()=>{await callApp(x.kind,'POST','command',{body:{name:x.taskName}});await render()},job?'turns':'')
  return [x.name,off?'disabled':roughly(x.interval*60000).replace(/^an? /,'1 '),agoCell(x.lastExecution,moving),new Date(x.lastStartTime).getFullYear()<2010?'-':x.lastDuration.slice(0,8),off?'-':due?job?.status==='queued'?'queued':'now':agoCell(x.nextExecution,moving),actions(start)]
 },null))
 show(el('h2','Queue'))
 show(el('p','One command runs at a time. Those that wait go on after a restart. Check interrupted work before you ask for it again.'))
 show(jobs.length?table(['Status','Name','Queued','Started','Ended','Duration','Message',''],jobs,x=>[
  badge(wordsOf(x.status),{failed:'bad',completed:'good',orphaned:'warn'}[x.status]||'blue'),commandName(x),agoCell(x.queued,moving),agoCell(x.started,moving),agoCell(x.ended,moving),x.duration||'',raw(el('span',x.message)),
  x.status==='queued'?actions(iconButton('Delete','Cancel '+x.commandName,()=>{if(confirm('Cancel “'+x.commandName+'”? It has not started yet.'))return change('cancel-command',{id:x.id})})):''
 ],null):el('p','No commands yet. Those of the last day are listed here.'))
 show(el('h2','Full Cycle'))
 show(el('p','RSS Sync and a full cycle send what they find when automatic sending is on. Otherwise releases wait in the queue. Wanted search on its own only queues releases.'))
 show(table(['Name','Schedule','Last Execution','Result',''],cycleSteps(o),([name,path,on])=>{
  const [,at,result]=(snap.tasks.find(t=>t.title==='task:'+path)?.status||'').match(/^([\d-]+ [\d:]+) UTC • (.*)$/s)||[]
  return [name,cfg.enabled&&on?'Enabled':'Off',agoCell(at,moving),raw(el('span',result||'-')),path==='delayed'?button('View delayed',()=>go('Queue')):path==='lists'?button('View lists',()=>go('Import Lists')):['dispatch','scene'].includes(path)?'Full cycle only':button('Run now',()=>change(path))]
 },null))
 everySecond(gen,()=>moving.forEach(f=>f()))
 // Without the connection that tells of changes, the page looks for itself.
 if(!linked&&jobs.some(runningCommand))setTimeout(()=>{if(gen===seq&&!busy())run(()=>render(true))},1800)
}

// Backup
const backupKind=name=>/^scheduled-/.test(name)?'Scheduled':/^before-restore-/.test(name)?'Before a Restore':/^pre-/.test(name)?'Before an Update':'Manual'
// Waits until Slayarr answers again after a restart. While it stops, it refuses every request.
async function restarted(){
 for(let n=0;n<240;n++){
  await new Promise(r=>setTimeout(r,500))
  try{if((await fetch(BASE+'/ping',{cache:'no-store'})).ok)return}catch{/* not yet */}
 }
 throw Error('Slayarr does not answer yet. Open this page again in a few minutes.')
}
// What happens one after another, each with a mark once it is done.
function stepList(...names){
 const list=el('ul','','steps'),items=names.map(name=>{const li=el('li');li.append(icon('More'),el('span',name));list.append(li);return li})
 const show=(n,glyph,cls,text)=>{const li=items[n];li.className=cls;li.firstChild.replaceWith(icon(glyph));li.ariaLabel=names[n]+': '+text}
 // `at` is the step that runs now. Those before it are done.
 return {list,go:at=>names.forEach((_,n)=>n<at?show(n,'Check','done','done'):n===at?show(n,'Refresh','turns','running'):show(n,'More','','waiting'))}
}
// Asks before a backup takes the place of everything. Without one, the person chooses a file.
function restoreWindow(backup){
 const steps=stepList('Restore','Restart','Reload')
 const restore=async file=>{
  steps.go(0)
  try{
   if(backup)await api('restore-backup',{id:backup.id})
   else{
    const res=await fetch(BASE+'/restore-file',{method:'POST',headers:{'X-Slayarr':'1'},body:file,redirect:'error'}),v=await res.json().catch(()=>({}))
    if(!res.ok)throw Error(v.error||'The restore failed (HTTP '+res.status+').')
   }
   steps.go(1);await restarted()
   // Whoever was signed in has to do so again, unless nothing was restored.
   const said=await fetch(BASE+'/restore-result',{method:'POST',headers:{'X-Slayarr':'1'}})
   if(!said.ok&&said.status!==401)throw Error((await said.json().catch(()=>({}))).error||'The restore failed.')
  }catch(e){steps.go(-1);throw e}
  steps.go(2);pageForms.length=0;drafts={};location.reload()
 }
 const cancel=button('Cancel',()=>$('modal').close())
 const says=[el('p','This replaces everything in Slayarr with what the backup has: movies and series, indexers and download clients, all settings, the queue and the history. Video files stay as they are.'),
  el('p','Slayarr first saves the data of today as a backup named before-restore, then it restarts. The address, the sign-in and the API key stay. You may have to sign in again.'),
  el('p','Afterwards the schedule, automatic sending and changes through the API are off, so that nothing starts by itself. Switch them on again under Tasks, Download Clients and General.')]
 if(backup)popup('Restore Backup',raw(el('p',backup.name+' • '+when(backup.time)+' • '+size(backup.size))),...says,steps.list,actions(cancel,button('Restore',()=>restore(),'danger')))
 else popup('Restore Backup',...says,steps.list,form([['file','Backup of Slayarr (.db)','','file',true]],'Restore',d=>restore(d.file)),actions(cancel))
}
async function backupPage(gen){
 const deleted=q==='retired',rows=await api(deleted?'retired-backups':'backups');if(gen!==seq)return
 settingsTools()
 if(!deleted){tool('Import','Back Up Now',()=>change('backup'));tool('History','Restore Backup',()=>restoreWindow());tool('Add','Import from Radarr or Sonarr',importBackup)}
 tool(deleted?'Back':'Delete',deleted?'Backups':'Deleted Backups',()=>go('Backup',deleted?'':'retired'))
 $('panel').append(el('h1',deleted?'Deleted Backups':'Backup'),el('p',deleted?'These still take up space. Returning one to the list changes nothing else.':'A backup holds the whole database, without media files. Your keys and passwords are in it in plain text, so keep it private.'))
 if(!deleted)$('panel').append(settingsForm('backup',[['backupInterval','Days between backups (1–7)',prefs.host.backupInterval,'number',true],['backupRetention','Days to keep them (1–90)',prefs.host.backupRetention,'number',true]],d=>storePreferences('host',{backupInterval:Number(d.backupInterval),backupRetention:Number(d.backupRetention)})))
 if(!rows.length)return empty(deleted?'No deleted backups':'No backups yet',deleted?'Backups that you delete wait here until you delete them for good.':'Slayarr makes one by itself while the schedule is on. Back Up Now makes one at once.')
 table(['Type','Name','Size','Time','Actions'],rows,x=>{
  const kind=badge(backupKind(x.name))
  if(deleted)return [kind,raw(el('span',x.name)),size(x.size),dateCell(x.time),actions(button('Return to list',()=>change('recover-backup',{id:x.id})),button('Delete for good',()=>{if(confirm('Delete '+x.name+' for good? This cannot be undone.'))return change('erase-backup',{id:x.id})}))]
  const file=el('a',x.name);file.href=BASE+'/backup-file/'+x.name;file.download=x.name;file.title='Download '+x.name
  return [kind,raw(file),size(x.size),dateCell(x.time),actions(iconButton('History','Restore '+x.name,()=>restoreWindow(x)),iconButton('Check','Verify '+x.name,()=>change('verify-backup',x)),
   iconButton('Delete','Delete '+x.name,()=>{if(confirm('Delete '+x.name+'? It moves to Deleted Backups, where you can bring it back.'))return change('retire-backup',{id:x.id})}))]
 })
}

// Updates
function changeLists(changes){
 return [['New',changes?.new],['Fixed',changes?.fixed]].flatMap(([title,lines])=>{if(!lines?.length)return [];const list=el('ul');list.append(...lines.map(text=>raw(el('li',text))));return [el('h4',title),list]})
}
async function updatesPage(gen){
 const {versions,error}=await api('updates');if(gen!==seq)return
 const newer=versions.find(v=>v.installable),known=versions.some(v=>v.url),show=n=>$('panel').append(n)
 const state=(glyph,cls,text)=>{const mark=el('span','','state '+cls);mark.append(icon(glyph));return block('updatestate',mark,el('span',text))}
 tool('Refresh','Refresh',render);tool('Check','Check for Updates',()=>change('check-updates'))
 show(el('h1','Updates'))
 if(newer)show(state('Warn','warned','Version '+newer.version+' is available. Slayarr cannot install it by itself. To update, pull the new image and start the container again.'))
 else show(known?state('Check','fine','The latest version of Slayarr is installed'):el('p','No released versions are known yet. Slayarr reads them from GitHub.'))
 if(error)show(el('p','The last check failed: '+error))
 for(const v of versions){
  const name=v.url?outside(v.version,v.url):el('span',v.version),date=el('span',formatDate(localTime(v.releaseDate),prefs.look.shortDateFormat)),marks=[],changes=changeLists(v.changes)
  date.title=exactTime(v.releaseDate)
  if(v.branch&&v.branch!=='main')marks.push(raw(badge(v.branch)))
  if(v.installed||v.installedOn){const mark=badge(v.installed?'Currently Installed':'Previously Installed',v.installed?'good':'');if(v.installedOn)mark.title=exactTime(v.installedOn);marks.push(mark)}

  show(block('release',block('releasehead',raw(name),el('span','—'),date,...marks),...changes.length?changes:[el('p','Maintenance Release')]))
 }
}

// Events
const eventColumns=[column('level','Level',true,false),column('time','Time',true),column('logger','Component',true,false),column('message','Message',true,false)]
const eventMarks={warn:['Warn','warned','Warning'],error:['Warn','failed','Error'],fatal:['Warn','failed','Fatal']}
const eventMark=x=>eventMarks[x.level]||['Info','',wordsOf(x.level)]
function eventDetailsWindow(x){popup('Details',factList([['Level',eventMark(x)[2]],['Time',exactTime(x.time)],['Component',x.logger]]),el('h3','Message'),raw(el('pre',x.message,'logbody')),actions(button('Copy',()=>copyText(x.message,'The message'))))}
async function eventsPage(gen){
 const store='list-events',choice={sort:'time',down:true,size:50,filter:'all'};try{Object.assign(choice,JSON.parse(localStorage[store]))}catch{/* nothing was chosen yet */}
 choice.arranged=eventColumns.map(c=>[c[0],true]);let turn=0
 const levels=[['all','All'],['info','Info'],['warn','Warn'],['error','Error']],fresh=()=>{after='';localStorage[store]=JSON.stringify({down:choice.down,size:choice.size,filter:choice.filter});return load()}
 async function load(){
  const mine=++turn,got=await callApp('movie','GET','log',{query:{page:after||1,pageSize:choice.size,sortKey:'time',sortDirection:choice.down?'descending':'ascending',...choice.filter==='all'?{}:{level:choice.filter}}});if(gen!==seq||mine!==turn)return
  // The page in front may be gone, because the log was cleared.
  const pages=Math.max(1,Math.ceil(got.totalRecords/choice.size));if(got.page>pages){after=String(pages);return load()}
  $('results').replaceChildren();$('paging').replaceChildren();filtering.classList.toggle('on',choice.filter!=='all')
  if(!got.records.length)return choice.filter==='all'?empty('No events found','What Slayarr does is listed here.'):empty('Nothing matches this filter','Choose another filter to see more.')
  listTable({columns:eventColumns,choice,rows:got.records,titled:'message',sorted:key=>{sortBy(choice,key);return fresh()},cells:{
   level:[x=>{const [glyph,cls,name]=eventMark(x),mark=el('span','','state '+cls);mark.append(icon(glyph));mark.role='img';mark.title=mark.ariaLabel=name;return mark}],time:[x=>dateCell(x.time)],logger:[x=>x.logger,true],message:[x=>link(x.message,()=>eventDetailsWindow(x)),true]}})
  listPager(got.page,pages,got.totalRecords,n=>{after=String(n);scrollTo(0,0);return load()})
 }
 $('panel').append(el('h1','Events'))
 tool('Refresh','Refresh',()=>{after='';return load()})
 tool('Delete','Clear',async()=>{if(!confirm('Clear all events? The log files show the same events, so they are cleared, too.'))return;await runTask('movie',{name:'ClearLog'});after='';await load();note('Events cleared')})
 toolMenu('View','Options',()=>{tableOptions({choice,save:()=>run(fresh),paged:true})})
 const filtering=toolMenu('Filter','Filter',()=>levels.map(([key,name])=>menuItem(name,choice.filter===key&&'✓',()=>{choice.filter=key;return fresh()})))
 redraw=load;await load()
}

// Log Files: the events as text, a thousand in each, and what is known about each version that ran here.
async function logFilesPage(gen){
 const updater=/^update/.test(q),files=await api(updater?'update-files':'log-files');if(gen!==seq)return
 const read=async x=>(await api(updater?'update-text':'log-text',{filename:x.filename})).text
 tool('Refresh','Refresh',render)
 tool('Delete','Clear',async()=>{if(!confirm(updater?'Clear the updater log files?':'Clear the log files? Events shows the same events, so it is cleared, too.'))return;await runTask('movie',{name:updater?'DeleteUpdateLogFiles':'DeleteLogFiles'});await render();note('Log files cleared')})
 const tabs=block('tabs',button('Log Files',()=>go('Log Files'),updater?'':'selected'),button('Updater Log Files',()=>go('Log Files','update'),updater?'selected':''))
 $('panel').append(block('homeheading',el('h1','Log Files'),tabs))
 if(updater)$('panel').append(el('p','Each file says when a version first ran here, and what it did to the database.'))
 else $('panel').append(el('p','Slayarr keeps its log in the database and shows up to 1,000 events in each file. Addresses and keys are left out, but look through a file before you share it.'),block('hint',el('p','How much the container itself writes is up to the log level.'),link('General Settings',()=>go('General'))))
 if(!files.length)return empty('No log files','What Slayarr does is written down here.')
 table(['Filename','Last Write Time','Actions'],files,x=>[raw(el('span',x.filename)),dateCell(x.lastWriteTime),actions(button('View',async()=>{const text=await read(x);if(gen!==seq)return;popup(x.filename,raw(el('pre',text,'logbody')));widen()}),
  button('Download',async()=>{const a=el('a');a.href=URL.createObjectURL(new Blob([await read(x)],{type:'text/plain'}));a.download=x.filename;a.click();setTimeout(()=>URL.revokeObjectURL(a.href),1000)}))])
}
