// Settings → Indexers and Download Clients. Each entry serves films and series, and its window has the shared
// settings once and then those of either type.
const libraryNames=[['movie','Movies'],['series','Series']]
const secretField=f=>['apiKey','password'].includes(f.privacy)||f.type==='password'
// The settings of a copy. A saved key or password isn't known to the page, so it has to be typed again.
const copied=fields=>(fields||[]).map(f=>secretField(f)?{...f,value:'',saved:false}:f)
// What films and series have in common is said once.
function perLibrary(r,show){
 const each=libraryNames.filter(([k])=>r[k].offered&&r[k].used).map(([k,name])=>[name,show(r[k])])
 return new Set(each.map(x=>x[1])).size===1?each[0][1]:each.map(x=>x[0]+': '+x[1]).join(' • ')
}
// Tests one after another, because indexers and clients may only be asked at their own pace.
async function testAll(rows,test,results,then){
 results.clear();let failed=0
 for(const [n,r] of rows.entries()){
  note('Testing '+r.name+' ('+(n+1)+' of '+rows.length+')')
  try{await test(r);results.set(r.id,'')}catch(e){failed++;results.set(r.id,e.message)}
 }
 await then?.();await render();note(!rows.length?'Nothing is switched on':failed?failed+' of '+rows.length+' failed':'All tests passed',failed>0)
}
const testBadge=(results,id)=>results.has(id)?results.get(id)?raw(block('labels',badge('Failed','bad'),raw(el('span',results.get(id))))):badge('Test passed','good'):''
// Tags for many entries at once. `save` gets the tags and how they apply.
async function manyTags(count,save,more=[]){
 const known=(await callApp('movie','GET','tag')).map(t=>t.label)
 const f=form([...more,['tags','Tags, separated by commas',''],['how','Apply Tags','add',[['add','Add'],['remove','Remove'],['replace','Replace']],false,{help:'Replace without any tags clears them all'}]],'Apply',save)
 suggestTags(f.elements.tags,known);over('Set Tags',el('p',count+' selected'),asking(f))
}

// Indexers
const testedIndexers=new Map(),testIndexer=r=>api('test-indexer',{title:r.title})
const testIndexers=rows=>testAll(rows.filter(r=>r.enabled).map(r=>({...r,name:r.title})),testIndexer,testedIndexers)
// The settings of Prowlarr's trackers, in the form that the others have.
const trackerField=f=>({...f,value:f.type==='checkbox'?f.value===true||f.value==='true':f.value,...f.type==='select'?{selectOptions:(f.options||[]).map(o=>Array.isArray(o)?{value:o[0],name:o[1]}:{value:o,name:o})}:{},...f.saved&&f.type==='password'?{helpText:'Saved. Leave it empty to keep it.'}:{}})
function indexerEditor(r,extra){
 const {clients,profiles,tags}=extra,saved=r.id!=null,typed=!!r.implementation,plain=!typed&&!r.kind,on=v=>Number(v??true)
 const act=action=>callApp(r.own,'POST','indexer/action/'+action,{body:{...saved?{id:r.id}:{},implementation:r.implementation,fields:inputs.read()}})
 const list=r.kind?(r.fields||[]).map(trackerField):r.fields||[],inputs=providerFields(list.filter(f=>f.type!=='info'),typed?act:undefined)
 const search=r.supportsSearch!==false,noSearch=search?{}:{warn:'This indexer cannot be searched'},off=[]
 const parts=libraryNames.filter(([k])=>!r.own||r.own===k).flatMap(([k,name])=>{
  const p=r[k]||{offered:true,used:true};if(!p.offered){off.push(name);return []}
  return [name,[k+'.used','Use for '+name,on(p.used),addYes],
   [k+'.rss','Enable RSS',on(p.rss),addYes,false,{help:'Looks at the newest releases every now and then'}],
   ...search?[[k+'.automatic','Enable Automatic Search',on(p.automatic),addYes,false,{help:'For searches that Slayarr starts, or that you start without choosing a release'}],[k+'.interactive','Enable Interactive Search',on(p.interactive),addYes,false,{help:'For searches where you choose the release'}]]:[],
   [k+'.priority','Indexer Priority',p.priority??25,'number',true,{min:1,max:50,help:'From 1 (best) to 50. Decides between releases that are otherwise equal.'}],
   ...k==='series'?[[k+'.season','Maximum Single Episode Age (days)',p.season??0,'number',true,{min:0,help:'A search for a whole season whose last episode is older than this only takes season packs. Zero means no limit.'}],
    [k+'.searches','Single Episode Searches per Day',p.searches??0,'number',true,{min:0,max:100000,help:'How many episodes this indexer may be asked for one by one in 24 hours, after searches for whole seasons. Each episode counts once, but can take more than one request. Only used when Search for Missing Episodes One by One is on. Zero means no limit.'}]]:[],
   [k+'.tags','Tags',p.tags||'','text',false,{help:'Only for '+name.toLowerCase()+' with one of these tags. Without tags, for all.'}]]
 })
 const f=form([['name','Name',r.title||'','text',true],['enabled','Enable',on(r.enabled),addYes],'Settings',
  ...plain?[['url','API URL','','url',!saved,{help:'Newznab or Torznab address with its API key.'+(saved?' Leave it empty to keep the saved one.':'')}]]:[],
  ...typed?[]:[['cats','Categories',r.cats||'','text',false,{help:'Category numbers, separated by commas'}],['ratio','Seed Ratio',r.ratio??'','text',false,{help:'Ratio to reach before a torrent stops. Empty leaves it to the download client.'}],['minutes','Seed Time (minutes)',r.minutes??'','text',false,{help:'Empty leaves it to the download client'}]],
  ['queries','Query Limit',r.limits?.queries??'','number',false,{min:1,max:1000000,help:'How many queries Slayarr may make to this indexer in a day or hour. RSS, searches and each further page count. Empty means no limit.',advanced:true}],
  ['grabs','Grab Limit',r.limits?.grabs??'','number',false,{min:1,max:1000000,help:'How many releases Slayarr may fetch from this indexer in a day or hour. Releases found after that wait in the queue. Empty means no limit.',advanced:true}],
  ['per','Limits Unit',r.limits?.per||'day',[['day','Day'],['hour','Hour']],false,{help:'The time that both limits are for, counted back from now',advanced:true}],
  ['client','Download Client',r.client||'',[['','(Any)'],...clients.filter(c=>c.key===r.client||!r.protocol||c.protocol===r.protocol).map(c=>[c.key,c.name]),...r.client&&!clients.some(c=>c.key===r.client)?[[r.client,'Removed client']]:[]],false,{help:'Which client gets releases of this indexer'}],
  ['profile','Sync Profile',r.profile||0,[[0,'(None)'],...profiles.map(p=>[p.id,p.name])],false,{help:'What a profile switches off stays off for movies and for series',advanced:true}],
  ...parts],'Save',d=>changeTried('indexer-save',{body:JSON.stringify(body(d))},!saved))
 const read=f.read
 function body(d=read()){
  const part=k=>d[k+'.used']===undefined?undefined:{used:d[k+'.used']==='1',rss:d[k+'.rss']==='1',automatic:d[k+'.automatic']==='1',interactive:d[k+'.interactive']==='1',priority:Number(d[k+'.priority']),tags:d[k+'.tags'],...k==='series'?{season:Number(d[k+'.season']),searches:Number(d[k+'.searches'])}:{}}
  return {...saved?{id:r.id}:{},name:d.name,enabled:d.enabled==='1',implementation:r.implementation,kind:r.kind,own:r.own,...typed||r.kind&&r.fields?{fields:inputs.read()}:{},url:d.url,cats:d.cats,ratio:d.ratio,minutes:d.minutes,limits:{queries:d.queries?Number(d.queries):null,grabs:d.grabs?Number(d.grabs):null,per:d.per},client:d.client,profile:Number(d.profile),movie:part('movie'),series:part('series')}
 }
 const at=[...f.querySelectorAll('h3')].find(h=>h.textContent==='Settings')
 at.after(...r.broken?[el('p',r.broken,'warning')]:[],...r.notes?[raw(el('p',r.notes))]:[],...list.filter(f=>f.type==='info').map(f=>raw(el('p',f.label===f.value?f.value:f.label+': '+f.value))),...inputs.nodes.map(n=>n.node))
 watchFields(f,()=>inputs.read())
 showWhen(f,Object.fromEntries(libraryNames.flatMap(([k])=>['rss','automatic','interactive','priority','season','searches','tags'].map(x=>[k+'.'+x,d=>d[k+'.used']!=='0']).filter(([n])=>f.elements[n]))))
 for(const [k] of libraryNames)if(f.elements[k+'.tags'])suggestTags(f.elements[k+'.tags'],tags)
 if(noSearch.warn)at.after(el('p',noSearch.warn+', only read for new releases.'))
 const caps=block('rowtext'),end=f.lastElementChild
 if(!f.querySelector('.advancedswitch'))end.prepend(advancedButton())
 if(typed)end.prepend(button('Test',async()=>{if(!f.reportValidity())return;await callApp(r.own,'POST','indexer/test',{body:{...saved?{id:r.id}:{},name:f.elements.name.value,implementation:r.implementation,fields:inputs.read()}});note('Test passed')}))
 const other=r.own&&libraryNames.find(([k])=>k!==r.own)
 popup(saved?'Edit Indexer • '+r.title:'Add Indexer • '+(r.implementationName||'Newznab / Torznab'),asking(f),
  ...off.map(name=>el('p',name+' are switched off under Indexers → Applications.')),
  ...saved&&other&&r.both?[el('p','These settings are for '+(r.own==='movie'?'movies':'series')+'. '+other[1]+' have their own categories and options here, and so an entry of their own.'),actions(button('Clone for '+other[1],async()=>{
   const model=(await callApp(other[0],'GET','indexer/schema')).find(s=>s.implementation===r.implementation),had=new Map(copied(r.fields).map(f=>[f.name,f.value]))
   indexerEditor({...model,own:other[0],title:r.title+' - '+other[1],fields:model.fields.map(f=>had.has(f.name)&&!/categories|failDownloads|requiredFlags/i.test(f.name)?{...f,value:had.get(f.name)}:f)},extra)
  }))]:[],
  el('p','Keys, cookies and passwords are stored in plain text.'),
  ...saved?[actions(button('Read capabilities',async()=>{const c=await api('caps',{title:r.title});caps.replaceChildren(raw(el('p',Object.entries(c.modes).map(([k,v])=>k+' ('+v.join(', ')+')').join(' • '))),raw(el('small',c.categories.map(x=>x.id+' '+x.name).join(' · '))))})),caps]:[])
}
// A change in a field that the form itself doesn't list, such as ticked boxes, counts for the question before closing.
function watchFields(f,read){
 const x=el('input');x.type='hidden';x.name='provider';Object.defineProperty(x,'value',{get:()=>JSON.stringify(read())});f.append(x);f.append(f.lastElementChild.previousElementSibling)
}
async function indexerExtra(){
 const [{clients},profiles,tags]=await Promise.all([api('options'),api('sync-profiles'),callApp('movie','GET','tag')])
 return {clients,profiles,tags:tags.map(t=>t.label)}
}
async function indexer(){
 const [films,series,trackers,extra]=await Promise.all([callApp('movie','GET','indexer/schema'),callApp('series','GET','indexer/schema'),api('tracker-types'),indexerExtra()])
 // The trackers at the address from the settings. One is fetched when it is chosen.
 let offered=[],trouble='';try{offered=await api('definition-list')}catch(e){trouble='The trackers at your address could not be read. '+e.message}
 const kinds=new Set(trackers.map(t=>t.kind)),describe=t=>[t.group,t.privacy,t.language].filter(Boolean).join(' · '),add=t=>indexerEditor({kind:t.kind,title:t.name,implementationName:t.name,notes:t.description,fields:t.fields},extra)
 const known=[['movie',films],['series',series]].flatMap(([own,list])=>list.filter(s=>s.implementation!=='Generic').flatMap(s=>[s,...s.presets||[]].map(x=>({name:x.name||s.implementationName,hint:(x.name?s.implementationName+' · ':'')+(own==='movie'?'For movies':'For series'),usenet:s.protocol==='usenet',open:()=>indexerEditor({...s,...x,title:x.name||s.implementationName,own},extra)}))))
 const sorted=usenet=>known.filter(k=>k.usenet===usenet).sort((a,b)=>/^(new|tor)znab$/i.test(b.name)-/^(new|tor)znab$/i.test(a.name))
 picker('Add Indexer',[
  ['For movies and series',[{name:'Feed address',hint:'Newznab or Torznab',open:()=>indexerEditor({},extra)}]],['Usenet',sorted(true)],['Torrents',sorted(false)],
  ['More indexers, for movies and series',trackers.map(t=>({name:t.name,hint:describe(t),open:()=>add(t)}))],
  ['From your address, for movies and series',offered.filter(t=>!kinds.has('cardigann:'+t.id)).map(t=>({name:t.name,hint:describe(t),open:async()=>add(await api('fetch-definition',{id:t.id}))}))]
 ],{find:'Find an indexer',intro:[el('p','More trackers come from Prowlarr definition files (.yml). Import the files, or enter an address that lists them under Tracker Definitions in Settings → Indexers. Slayarr does not supply any.'),...trouble?[el('p',trouble,'warning')]:[],actions(button('Import definitions',importDefinitions),button('Manage definitions',manageDefinitions))]})
}
const modeNames=[['rss','RSS'],['automatic','Automatic'],['interactive','Interactive']],yesOr=v=>v?'Yes':'No'
function manageIndexers(){
 const cells={title:[r=>r.title,true],protocol:[r=>r.protocol||'—'],implementation:[r=>r.implementationName||'—',true],...Object.fromEntries(modeNames.map(([k])=>[k,[r=>perLibrary(r,p=>yesOr(r.enabled&&p[k]))]])),priority:[r=>perLibrary(r,p=>String(p.priority))],season:[r=>r.series.used&&r.series.offered?r.series.season:'—'],tags:[r=>perLibrary(r,p=>p.tags),true]}
 const whom=['kind','For','both',[['both','Movies and series'],['movie','Movies'],['series','Series']]]
 const each=async(some,kind,body)=>{for(const [k] of libraryNames)if(kind==='both'||kind===k){const ids=some.filter(r=>r[k].used&&r[k].offered).map(r=>r.id);if(ids.length)await callApp(k,'PUT','indexer/bulk',{body:{ids,...await body(k)}})}}
 return manageMany('Manage Indexers',[column('title','Name',true),column('protocol','Protocol',true),column('implementation','Implementation',true),...modeNames.map(([k,n])=>column(k,n,true)),column('priority','Priority',true),column('season','Max Episode Age',true),column('tags','Tags',true)],cells,
  Object.fromEntries(Object.entries(cells).map(([k,[show]])=>[k,r=>k==='priority'?Math.min(...libraryNames.map(([l])=>r[l].priority)):typeof show(r)==='string'?show(r).toLowerCase():show(r)])),()=>api('indexer-rows'),[
  ['Delete',async(some,done)=>{if(!confirm('Delete '+some.length+(some.length===1?' indexer':' indexers')+' for movies, series and searches?'))return;for(const r of some)await api('remove',{title:r.title});await done(some.length+' deleted')}],
  ['Set Tags',(some,done)=>manyTags(some.length,async d=>{await each(some,d.kind,async k=>({tags:await tagNumbers(k,d.tags),applyTags:d.how}));await done('Tags of '+some.length+' changed')},[whom])],
  ['Edit',(some,done)=>{over('Edit Indexers',el('p',some.length+' selected'),asking(form([whom,['rss','Enable RSS','',bulkChoice],['automatic','Enable Automatic Search','',bulkChoice],['interactive','Enable Interactive Search','',bulkChoice],['priority','Priority','','number',false,{min:1,max:50}],['season','Maximum Single Episode Age (days)','','number',false,{min:0,help:'Series only'}]],'Apply Changes',async d=>{
   const body={...d.rss?{enableRss:d.rss==='1'}:{},...d.automatic?{enableAutomaticSearch:d.automatic==='1'}:{},...d.interactive?{enableInteractiveSearch:d.interactive==='1'}:{},...d.priority?{priority:Number(d.priority)}:{}},season=d.season===''?{}:{seasonSearchMaximumSingleEpisodeAge:Number(d.season)}
   if(Object.keys({...body,...season}).length)await each(some,d.kind,k=>({...body,...k==='series'?season:{}}))
   await done(some.length+' changed')
  })))},true]])
}
// What an indexer with limits has had of them.
function limitLine({queries,grabs,per,asked,grabbed}){
 const parts=[...queries?['Queries '+asked+' of '+queries]:[],...grabs?['Grabs '+grabbed+' of '+grabs]:[]]
 return parts.length?[el('small',parts.join(' • ')+(per==='hour'?' in the last hour':' in the last 24 hours')),...queries&&asked>=queries?[badge('Query limit reached','bad')]:[],...grabs&&grabbed>=grabs?[badge('Grab limit reached','bad')]:[]]:[]
}
async function indexersPage(gen){
 const [rows,extra,p,o]=await Promise.all([api('indexer-rows'),indexerExtra(),api('preferences'),api('options')]);if(gen!==seq)return
 const names=new Map(extra.clients.map(c=>[c.key,c.name]))
 settingsTools();tool('Add','Add Indexer',indexer);tool('Check','Test All Indexers',()=>testIndexers(rows))
 tool('Edit','Manage Indexers',manageIndexers);tool('Refresh','RSS Sync',()=>change('poll'));tool('Search','Search',()=>go('Search'));tool('Activity','Statistics',()=>go('Indexer Statistics'))
 $('panel').append(el('h1','Indexers'),el('p','Where Slayarr looks for releases, for movies and for series.'))
 const cards=el('div','','cards')
 cards.append(...rows.map(r=>block('card',block('cardhead',raw(link(r.title,()=>indexerEditor(r,extra))),badge(r.enabled?'Enabled':'Disabled',r.enabled?'good':'')),
  block('cardbody',block('labels',raw(el('span',r.implementationName||r.kind)),r.protocol?badge(r.protocol):''),
   ...libraryNames.filter(([k])=>r[k].offered&&(!r.own||r.own===k)).map(([k,name])=>el('small',name+': '+(r[k].used?[modeNames.filter(([m])=>r[k][m]).map(m=>m[1]).join(', ')||'Off','Priority '+r[k].priority].join(' • '):'Not used'))),
   ...libraryNames.filter(([k])=>r[k].offered&&r[k].used&&r[k].tags).map(([k,name])=>raw(el('small',name+' with '+r[k].tags))),
   ...limitLine(r.limits),
   r.client?raw(el('small','Client: '+(names.get(r.client)||'Removed client'))):'',r.retry?badge('Paused after failures until '+when(r.retry),'bad'):'',r.broken?badge('Definition missing','bad'):'',testBadge(testedIndexers,r.id)),
  actions(button('Edit',()=>indexerEditor(r,extra)),button('Clone',()=>indexerEditor({...r,id:undefined,title:r.title+' - Copy',fields:r.fields&&copied(r.fields)},extra)),button('Test',async()=>{const {message}=await testIndexer(r);testedIndexers.set(r.id,'');await render();note(r.title+': '+message)}),button('Remove',()=>leave('indexer',r.title,'remove',{title:r.title}))))))
 $('panel').append(rows.length?cards:el('p','There are no indexers yet. Add one to search for releases.'),actions(button('Add Indexer',indexer,'primary')))
 const x=(key,label,type,more)=>['indexer',key,label,type,more]
 settingGroup('Options',{indexer:p.indexer},[x('minimumAge','Minimum Age (minutes)','number',{min:0}),x('retention','Retention (days)','number',{min:0}),x('maximumSize','Maximum Size (MB)','number',{min:0}),x('rssSyncInterval','RSS Sync Interval (minutes)','number',{min:0,max:1440}),
  x('preferIndexerFlags','Prefer Indexer Flags'),x('availabilityDelay','Availability Delay (days)'),x('whitelistedHardcodedSubs','Whitelisted Subtitle Tags','text'),x('allowHardcodedSubs','Allow Hardcoded Subs')],{caption:'For every indexer.'})
 $('panel').append(el('h3','Searches'),el('p','IMDb and TheTVDB IDs find releases more reliably than names. If they find nothing, Slayarr searches by name.'),settingsForm('indexers',[
  ['backlog','Wanted titles to search in each cycle',o.backlog||0,'number',true,{min:0,max:10,help:'Up to 10. Zero leaves missing titles to new releases and your own searches.'}],
  ['id_search','Search by IMDb and TheTVDB ID',Number(o.id_search||0),addYes,false,{help:'Where the indexer supports it'}],
  ['more_pages','Read more than one page of results',Number(o.more_pages||0),addYes,false,{help:'Finds more releases, but each page counts towards the daily limit of an indexer'}],
  ['episode_search','Search for Missing Episodes One by One',Number(o.episode_search||0),addYes,false,{help:'After you search for a season or series, also looks for each aired, monitored episode that is still missing. Finds more, but takes many more requests. Each indexer can have a daily limit in its own settings.'}]],d=>api('configure',d)),
  el('h3','Tracker Definitions'),el('p','Enter an address to choose its trackers under Add Indexer. Newer versions of the definitions that your indexers use can be fetched from there once a day.'),settingsForm('definitions',[
  ['definition_updates','Update definitions daily',Number(o.definition_updates||0),addYes],['definition_source','Address of the definitions (https)',o.definition_source||'','url',false,{help:'The ID of a definition is added to the end, or takes the place of {id}'}]],d=>api('configure',d)),
  actions(button('Import definitions',importDefinitions),button('Manage definitions',manageDefinitions)))
}

// Download clients
const testedClients=new Map(),testClient=c=>api('client',{client:c.key})
const testClients=(clients,then)=>testAll(clients.filter(c=>c.enable),testClient,testedClients,then)
// The settings that say where a client is and how to sign in there.
const ADDRESS=['host','port','useSsl','username','password','apiKey','secretToken','appId','appToken','urlBase','apiUrl','rpcPath']
const clientKinds=[['qb','qBittorrent'],['sab','SABnzbd'],['nzb','NZBGet'],['aria','aria2'],['trans','Transmission'],['deluge','Deluge'],['rtor','rTorrent'],['utor','uTorrent'],['flood','Flood'],['dst','Download Station (torrents)'],['dsn','Download Station (Usenet)'],['hole','Torrent Blackhole'],['nzbhole','Usenet Blackhole'],['pneu','Pneumatic'],['freebox','Freebox'],['vortex','NZBVortex'],['hadouken','Hadouken'],['rqbit','RQBit'],['tribler','Tribler'],['vuze','Vuze']]
const usenetKinds=['sab','nzb','dsn','nzbhole','pneu','vortex']
async function clientEditor(c,copy){
 const [kind,title]=clientKinds.find(k=>k[0]===(c.key||c.kind).split('-')[0]),saved=!!c.key&&!copy,[given,tags]=await Promise.all([c.fields||api('client-fields',{kind}),callApp('movie','GET','tag')])
 const fields=copy?copied(given):given,own=fields.filter(f=>ADDRESS.includes(f.name)),rest=fields.filter(f=>!own.includes(f)),of=app=>rest.filter(f=>(f.app||'')===app).map(setting)
 const part=(name,all)=>all.length?[name,...all]:[],data=d=>({...d,kind:saved?c.key:kind,add:saved?0:1})
 const f=form([['label','Name',copy?c.name+' - Copy':c.name||title,'text',true],['enable','Enable',Number(c.enable??true),addYes],
  ...part('Settings',[...own.map(setting),...of('')]),...part('Movies',of('radarr')),...part('Series',of('sonarr')),
  'Use',['priority','Client Priority',c.priority||1,'number',true,{min:1,max:50,help:'From 1 (first) to 50. Clients with the same priority take turns.'}],['tags','Tags',c.tagNames||'','text',false,{help:'Only for titles with one of these tags. Without tags, for all.'}],
  'Completed Download Handling',['remove_completed','Remove Completed',Number(c.removeCompletedDownloads??true),addYes,false,{help:'Takes imported downloads out of the client, after seeding'}],['remove_failed','Remove Failed',Number(c.removeFailedDownloads??true),addYes,false,{help:'Takes failed downloads out of the client'}]],'Save',d=>changeTried('save-client',data(d),!saved))
 suggestTags(f.elements.tags,tags.map(t=>t.label))
 f.lastElementChild.prepend(button('Test',async()=>{if(f.reportValidity())note((await api('save-client',{...data(f.read()),probe:1})).message)}))
 popup((saved?'Edit':'Add')+' Download Client • '+title,asking(f),el('p','Passwords and keys are stored in plain text. Changing the address of a client asks for them again.'+(kind==='qb'?' qBittorrent takes an API key (5.2 and later) or a username and password.':'')))
}
function manageClients(){
 const cells={name:[c=>c.name,true],protocol:[c=>c.protocol],implementation:[c=>c.implementationName,true],enable:[c=>yesOr(c.enable)],priority:[c=>c.priority],completed:[c=>yesOr(c.removeCompletedDownloads)],failed:[c=>yesOr(c.removeFailedDownloads)],tags:[c=>c.tagNames,true]}
 const put=(some,body)=>callApp('movie','PUT','downloadclient/bulk',{body:{ids:some.map(c=>c.id),...body}})
 return manageMany('Manage Download Clients',[column('name','Name',true),column('protocol','Protocol',true),column('implementation','Implementation',true),column('enable','Enabled',true),column('priority','Priority',true),column('completed','Remove Completed',true),column('failed','Remove Failed',true),column('tags','Tags',true)],cells,
  Object.fromEntries(Object.entries(cells).map(([k,[show]])=>[k,c=>typeof show(c)==='string'?show(c).toLowerCase():show(c)])),async()=>(await api('options')).clients,[
  ['Delete',async(some,done)=>{if(!confirm('Delete '+some.length+(some.length===1?' download client?':' download clients?')))return;await callApp('movie','DELETE','downloadclient/bulk',{body:{ids:some.map(c=>c.id)}});await done(some.length+' deleted')}],
  ['Set Tags',(some,done)=>manyTags(some.length,async d=>{await put(some,{tags:await tagNumbers('movie',d.tags),applyTags:d.how});await done('Tags of '+some.length+' changed')})],
  ['Edit',(some,done)=>{over('Edit Download Clients',el('p',some.length+' selected'),asking(form([['enable','Enabled','',bulkChoice],['priority','Priority','','number',false,{min:1,max:50}],['completed','Remove Completed','',bulkChoice],['failed','Remove Failed','',bulkChoice]],'Apply Changes',async d=>{
   const body={...d.enable?{enable:d.enable==='1'}:{},...d.priority?{priority:Number(d.priority)}:{},...d.completed?{removeCompletedDownloads:d.completed==='1'}:{},...d.failed?{removeFailedDownloads:d.failed==='1'}:{}}
   if(Object.keys(body).length)await put(some,body)
   await done(some.length+' changed')
  })))},true]])
}
function mappingEditor(i={}){
 popup((i.id?'Edit':'Add')+' Remote Path Mapping',asking(form([['host','Host',i.host,'text',true,{help:'As in the settings of the download client'}],['remotePath','Remote Path',i.remotePath,'text',true,{help:'The folder as the client names it'}],['localPath','Local Path',i.localPath||'/downloads/','folder',true,{help:'The same folder as Slayarr sees it, such as /downloads/'}]],'Save',d=>change('save-mapping',i.id?{...d,id:i.id}:d))))
}
const addClient=()=>picker('Add Download Client',[true,false].map(usenet=>[usenet?'Usenet':'Torrents',clientKinds.filter(k=>usenetKinds.includes(k[0])===usenet).map(k=>({name:k[1],open:()=>clientEditor({kind:k[0]})}))]))
async function clientsPage(gen){
 const [o,p,maps]=await Promise.all([api('options'),api('preferences'),api('mappings')]);if(gen!==seq)return
 settingsTools();tool('Add','Add Download Client',addClient);tool('Check','Test All Clients',()=>testClients(o.clients));tool('Edit','Manage Clients',manageClients)
 $('panel').append(el('h1','Download Clients'),el('p','The programs that download what Slayarr finds.'))
 const cards=el('div','','cards')
 cards.append(...o.clients.map(c=>block('card',block('cardhead',raw(link(c.name,()=>clientEditor(c))),badge(c.enable?'Enabled':'Disabled',c.enable?'good':'')),
  block('cardbody',block('labels',raw(el('span',c.implementationName)),badge(c.protocol)),el('small','Priority '+c.priority),c.tagNames?raw(el('small',c.tagNames)):'',testBadge(testedClients,c.id)),
  actions(button('Edit',()=>clientEditor(c)),button('Clone',()=>clientEditor(c,true)),button('Test',async()=>{const {message}=await testClient(c);testedClients.set(c.id,'');await render();note(c.name+': '+message)}),button('Remove',()=>leave('download client',c.name,'remove-client',{id:c.id}))))))
 $('panel').append(o.clients.length?cards:el('p','There are no download clients yet. Add one to send releases to it.'),actions(button('Add Download Client',addClient,'primary')))
 const sources={downloadclient:p.clients,filmclients:p.filmclients},x=(key,label,type,more)=>['downloadclient',key,label,type,more]
 settingGroup('Completed Download Handling',sources,[x('enableCompletedDownloadHandling','Enable'),['filmclients','checkForFinishedDownloadInterval','Check For Finished Downloads Interval (minutes)','number',{min:1,max:1440}],x('downloadClientWorkingFolders','Download Client Working Folders','text')],{caption:'What happens when a download is ready.'})
 settingGroup('Failed Download Handling',sources,[x('autoRedownloadFailed','Redownload Failed'),x('autoRedownloadFailedFromInteractiveSearch','Redownload Failed from Interactive Search','',{when:d=>d.autoRedownloadFailed==='1'})],{caption:'What happens when a download fails.'})
 $('panel').append(el('h3','Sending'),el('p','Whether Slayarr sends what it finds by itself. Otherwise releases wait in the queue.'),settingsForm('sending',[['dispatch','Send to download clients',Number(o.dispatch||0),addYes],['send_limit','Releases to send in each cycle',o.send_limit||3,'number',true,{min:0,max:20,help:'Up to 20. Zero sends all.'}]],d=>{
  if(d.dispatch==='1'&&!o.dispatch&&!confirm('Send new scheduled matches to configured download clients automatically?'))return false
  return api('configure',d)
 }),el('h3','Download Safety'),el('p','Torrents are checked as soon as the client knows their files. One with a blocked file type is deleted with its files, blocked and replaced. A torrent without progress moves to the end of the queue in its client, and the queue here recommends replacing it. It is never deleted for that.'),
 settingsForm('safety',[['block_files','Remove torrents with dangerous files',Number(o.block_files||0),addYes],['blocked_files','Blocked file types',o.blocked_files,'text',false,{help:'An empty field brings back the defaults'}],['hung_hours','Hours without progress before a torrent counts as hung',String(o.hung_hours),'number',true,{min:0,help:'Zero turns this off'}]],d=>api('configure',d)))
 $('results').append(el('h2','Remote Path Mappings'),el('p','Only needed when a client runs elsewhere and names its folders differently. The most specific mapping for a folder and host counts.'))
 if(maps.length)table(['Host','Remote Path','Local Path','Actions'],maps,i=>[raw(el('span',i.host)),raw(el('span',i.remotePath)),raw(el('span',i.localPath)),actions(button('Locate file',()=>locateRemote(i)),button('Edit',()=>mappingEditor(i)),button('Remove',()=>leave('path mapping',i.host+' '+i.remotePath,'delete-mapping',{id:i.id})))])
 $('results').append(actions(button('Add Remote Path Mapping',()=>mappingEditor()),button('Browse folders',()=>go('Files','/'))))
}
