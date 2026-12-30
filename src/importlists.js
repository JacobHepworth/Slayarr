// Settings → Import Lists. Films and series have lists, options and exclusions of their own.
// Saves a list or connection, which is tried first. Saving the same settings again keeps them anyway.
async function keepTried(kind,resource,body,id){
 const same=JSON.stringify([resource,kind,id,body]),again=refused===same
 refused=''
 try{return await callApp(kind,id?'PUT':'POST',resource+(id?'/'+id:''),{...again?{query:{forceSave:true}}:{},body})}
 catch(e){refused=same;throw again?e:Error(e.message+' Save again to keep these settings if the service is only unavailable for now.')}
}
const testedLists=new Map()
const listMonitor=[['movieOnly','Movie Only'],['movieAndCollection','Movie and Collection'],['none','None']]
const existingTags=[['none','Don’t Change','Only series that this list adds get its tags'],['add','Add Only','Series in the library get the tags and keep them'],['sync','Add and Remove','Series in the library get the tags, and lose them when they leave the list']]
const listOn=(kind,l)=>kind==='movie'?l.enabled:l.enableAutomaticAdd
const everyTime=l=>{const [,days,hours,minutes]=l.minRefreshInterval.match(/^(?:(\d+)\.)?(\d+):(\d+)/),of=(n,one)=>Number(n)?[Number(n)+' '+one+(Number(n)===1?'':'s')]:[];return [...of(days,'day'),...of(hours,'hour'),...of(minutes,'minute')].join(' ')}
async function listEditor(kind,c){
 const film=kind==='movie',saved=!!c.id,[roots,tags,languages]=await Promise.all([rootChoices(kind),callApp(kind,'GET','tag'),film?[]:callApp(kind,'GET','language')])
 const act=(action,more)=>callApp(kind,'POST','importlist/action/'+action,{...more?{query:more}:{},body:{...saved?{id:c.id}:{},implementation:c.implementation,fields:inputs.read()}}),inputs=providerFields(c.fields,act)
 const yes=(key,label,help,on=c[key])=>[key,label,Number(on),addYes,false,{help}]
 const profile=['qualityProfileId','Quality Profile',c.qualityProfileId,qualities,true,{help:'For titles that this list adds'}],root=['rootFolderPath','Root Folder',c.rootFolderPath?roots.short(c.rootFolderPath):roots[0]?.[0],roots,true,{help:'Where titles of this list go'}]
 const tagged=['tags',film?'Radarr Tags':'Sonarr Tags',tagNames(c.tags,tags),'text',false,{help:'For titles that this list adds'}]
 const f=form([['name','Name',c.name||c.implementationName,'text',true],...film?[
  yes('enabled','Enable','',saved||c.copy?c.enabled:true),yes('enableAuto','Enable Automatic Add','Adds the movies of this list to the library by itself. Otherwise they only appear in Discover.'),
  ['monitor','Monitor',c.monitor,listMonitor,false,{help:'Whether added movies, and their collections, are monitored'}],yes('searchOnAdd','Search on Add','Looks for releases as soon as a movie was added'),
  availabilityOf(c.minimumAvailability).with(0,'minimumAvailability').with(1,'Minimum Availability'),profile,root,tagged,'Settings']:[
  yes('enableAutomaticAdd','Enable Automatic Add','Adds the series of this list to the library by itself',saved||c.copy?c.enableAutomaticAdd:true),yes('searchForMissingEpisodes','Search for Missing Episodes','Looks for releases as soon as a series was added'),
  'Series',['shouldMonitor','Monitor',c.shouldMonitor,monitorChoices,false,{help:' '}],['monitorNewItems','Monitor New Seasons',c.monitorNewItems,[['all','All Seasons'],['none','No New Seasons']],false,{help:'Whether seasons that appear later are monitored'}],root,profile,
  ['language','Language',c.language?.id,languages.filter(l=>l.id>0).map(l=>[l.id,l.name]),true,{help:'For the names and summaries of series that this list adds'}],['seriesType','Series Type',c.seriesType,typeChoices,false,{help:' '}],yes('seasonFolder','Season Folder','A folder for each season'),
  'Settings','Tags',tagged,['tagExisting','Tag Existing',c.tagExisting,existingTags,false,{help:' '}]]],'Save',async()=>{
  await keepTried(kind,'importlist',await body(true),c.id);testedLists.delete(kind+c.id);await finished('Import list saved')
 })
 // `made` creates the tags that are new.
 async function body(made){
  const d=f.read(),out={implementation:c.implementation,configContract:c.configContract,fields:inputs.read(),...d,qualityProfileId:Number(d.qualityProfileId),tags:made?await tagNumbers(kind,d.tags):c.tags||[]}
  for(const key of ['enabled','enableAuto','searchOnAdd','enableAutomaticAdd','searchForMissingEpisodes','seasonFolder'])if(d[key]!==undefined)out[key]=d[key]==='1'
  if(d.language)out.language={id:Number(d.language)}
  delete out.provider;return {...saved?{id:c.id}:{},...out}
 }
 [...f.querySelectorAll('h3')].find(h=>h.textContent==='Settings').after(...inputs.nodes.map(n=>n.node))
 watchFields(f,()=>inputs.read());suggestTags(f.elements.tags,tags.map(t=>t.label));newRoot(f.elements.rootFolderPath,kind)
 const hints=film?[]:[['shouldMonitor',monitorChoices],['seriesType',typeChoices],['tagExisting',existingTags]]
 const tell=()=>{for(const [name,all] of hints)f.elements[name].closest('label').querySelector('small').textContent=all.find(x=>x[0]===f.elements[name].value)?.[2]||''}
 f.addEventListener('change',tell);tell()
 if(!film)liveLines(f.elements.tagExisting.closest('label'),[['With Add and Remove, a tag goes that you gave by hand, too. It stays while any list with that tag has the series.',true]])
 f.lastElementChild.prepend(...f.querySelector('.advancedswitch')?[]:inputs.tools,button('Test',async()=>{if(!f.reportValidity())return;await callApp(kind,'POST','importlist/test',{body:await body()});note('Test passed')}))
 popup((saved?'Edit':'Add')+' Import List • '+c.implementationName,asking(f),el('p','The list is read again every '+everyTime(c)+'.'))
}
// The kind of a new list, then its type. `preset` fills in a public TMDB list.
async function addList(preset,only){
 const kinds=libraryNames.filter(([k])=>!only||k===only),schemas=await Promise.all(kinds.map(([k])=>callApp(k,'GET','importlist/schema')))
 const open=(kind,k)=>listEditor(kind,preset?{...k,name:preset.name,fields:k.fields.map(f=>({...f,value:preset.fields.find(p=>p.name===f.name)?.value??f.value}))}:k)
 picker('Add Import List',kinds.map(([kind,name],n)=>[name,schemas[n].filter(k=>!preset||/^tmdblistimport$/i.test(k.implementation)).flatMap(k=>[{name:k.implementationName,hint:'Every '+everyTime(k),open:()=>open(kind,k)},...k.presets.map(p=>({name:p.name,hint:k.implementationName,open:()=>open(kind,{...k,...p})}))])]),{find:'Find a list'})
}
async function manageLists(kind){
 const film=kind==='movie',[roots,tags]=await Promise.all([rootChoices(kind),callApp(kind,'GET','tag')]),profiles=new Map(qualities.map(q=>[String(q[0]),q[1]])),bulk=(method,some,body)=>callApp(kind,method,'importlist/bulk',{body:{ids:some.map(l=>l.id),...body}})
 const cells={name:[l=>l.name,true],implementation:[l=>l.implementationName],qualityProfileId:[l=>profiles.get(String(l.qualityProfileId))||'—',true],...film?{minimumAvailability:[l=>availability[3].find(a=>a[0]===l.minimumAvailability)?.[1]||'Announced']}:{},rootFolderPath:[l=>roots.short(l.rootFolderPath),true],
  ...film?{enabled:[l=>yesOr(l.enabled)],enableAuto:[l=>yesOr(l.enableAuto)]}:{enableAutomaticAdd:[l=>yesOr(l.enableAutomaticAdd)]},tags:[l=>tagNames(l.tags,tags),true],...film?{}:{tagExisting:[l=>existingTags.find(t=>t[0]===l.tagExisting)?.[1]]}}
 const names={name:'Name',implementation:'Implementation',qualityProfileId:'Quality Profile',minimumAvailability:'Minimum Availability',rootFolderPath:'Root Folder',enabled:'Enabled',enableAuto:'Automatic Add',enableAutomaticAdd:'Automatic Add',tags:'Tags',tagExisting:'Tag Existing'}
 return manageMany('Manage Import Lists • '+(film?'Movies':'Series'),Object.keys(cells).map(k=>column(k,names[k],true)),cells,Object.fromEntries(Object.entries(cells).map(([k,[show]])=>[k,l=>(show(l)||'').toLowerCase()])),()=>callApp(kind,'GET','importlist'),[
  ['Delete',async(some,done)=>{if(!confirm('Delete '+some.length+(some.length===1?' import list?':' import lists?')+' Titles stay in the library.'))return;await bulk('DELETE',some);await done(some.length+' deleted')}],
  ['Set Tags',(some,done)=>manyTags(some.length,async d=>{await bulk('PUT',some,{tags:await tagNumbers(kind,d.tags),applyTags:d.how});await done('Tags of '+some.length+' changed')})],
  ['Edit',(some,done)=>{over('Edit Import Lists',el('p',some.length+' selected'),asking(form([...film?[['enabled','Enabled','',bulkChoice],['enableAuto','Automatic Add','',bulkChoice]]:[['enableAutomaticAdd','Automatic Add','',bulkChoice]],
   ['qualityProfileId','Quality Profile','',[sameChoice,...qualities]],...film?[['minimumAvailability','Minimum Availability','',[sameChoice,...availability[3]]]]:[],['rootFolderPath','Root Folder','',[sameChoice,...roots]],...film?[]:[['tagExisting','Tag Existing','',[sameChoice,...existingTags]]]],'Apply Changes',async d=>{
   const body=Object.fromEntries(Object.entries(d).filter(x=>x[1]!=='').map(([k,v])=>[k,/^enable/.test(k)?v==='1':k==='qualityProfileId'?Number(v):v]))
   if(Object.keys(body).length)await bulk('PUT',some,body)
   await done(Object.keys(body).length?some.length+' changed':'Nothing changed')
  })))},true]])
}
// Titles that no list adds
async function readExclusions(kind){
 if(kind==='movie')return callApp(kind,'GET','importlistexclusion')
 const all=[];for(let n=1;;n++){const found=await callApp(kind,'GET','importlistexclusion',{query:{page:n,pageSize:1000,sortKey:'title',sortDirection:'ascending'}});all.push(...found.records);if(!found.records.length||all.length>=found.totalRecords)return all}
}
function exclusionEditor(kind,x={}){
 const film=kind==='movie',site=film?'tmdbId':'tvdbId',name=film?'movieTitle':'title'
 popup((x.id?'Edit':'Add')+' Import List Exclusion',asking(form([[site,film?'TMDB ID':'TVDB ID',x[site],'number',true,{min:1}],[name,'Title',x[name],'text',true],...film?[['movieYear','Year',x.movieYear||'','number',false,{min:0}]]:[]],'Save',async d=>{
  await callApp(kind,x.id?'PUT':'POST','importlistexclusion'+(x.id?'/'+x.id:''),{body:{...x,...d,[site]:Number(d[site]),...film?{movieYear:Number(d.movieYear)}:{}}});await finished('Exclusion saved')
 })))
}
const exclusionChoices={movie:{sort:'title',down:false},series:{sort:'title',down:false}},exclusionPicks={movie:new Set(),series:new Set()}
function exclusionTable(kind,rows){
 const film=kind==='movie',name=film?'movieTitle':'title',site=film?'tmdbId':'tvdbId',columns=[column('title','Title',true),column('site',film?'TMDB ID':'TVDB ID',true),...film?[column('year','Year',true)]:[],actionColumn],choice=Object.assign(exclusionChoices[kind],{arranged:columns.map(c=>[c[0],true])})
 const by={title:x=>x[name].toLowerCase(),site:x=>x[site],year:x=>x.movieYear||0}[choice.sort],out=el('div'),ids=exclusionPicks[kind],known=new Set(rows.map(x=>x.id));for(const id of ids)if(!known.has(id))ids.delete(id)
 const sorted=rows.map(x=>({...x,name:x[name]})).sort((a,b)=>{const [x,y]=[by(a),by(b)];return (typeof x==='string'?x.localeCompare(y):x-y)*(choice.down?-1:1)}),picks=makePicks(ids,x=>x.id),gone=button('Delete Selected',async()=>{
  if(!ids.size||!confirm('Delete '+ids.size+(ids.size===1?' exclusion?':' exclusions?')+' Lists may add '+(ids.size===1?'this title':'these titles')+' again.'))return
  const count=ids.size;await callApp(kind,'DELETE','importlistexclusion/bulk',{body:{ids:[...ids]}});ids.clear();await finished(count+' deleted')
 })
 picks.changed=()=>{gone.disabled=!ids.size}
 if(rows.length)listTable({columns,choice,rows:sorted,picks,target:out,titled:'title',long:'exclusions-'+kind,sorted:key=>{sortBy(choice,key);run(()=>render())},cells:{title:[x=>x.name,true],site:[x=>x[site]],year:[x=>x.movieYear||''],
  actions:[x=>actions(button('Edit',()=>exclusionEditor(kind,x)),button('Remove',async()=>{if(!confirm('Remove the exclusion of “'+x.name+'”? Lists may add it again.'))return;await callApp(kind,'DELETE','importlistexclusion/'+x.id);await finished('Exclusion removed')}))]}})
 return [rows.length?out:el('p','Nothing is excluded.'),actions(button(film?'Add Movie Exclusion':'Add Series Exclusion',()=>exclusionEditor(kind)),...rows.length?[gone]:[])]
}
async function listsPage(gen){
 const [found,policy,films,series,noFilms,noSeries]=await Promise.all([api('lists'),api('list-policy'),callApp('movie','GET','importlist'),callApp('series','GET','importlist'),readExclusions('movie'),readExclusions('series')]);if(gen!==seq)return
 const state=new Map(found.lists.map(l=>[l.id,l])),all=[...films.map(l=>['movie',l]),...series.map(l=>['series',l])],test=(kind,l)=>callApp(kind,'POST','importlist/test',{body:l}),profiles=new Map(qualities.map(q=>[String(q[0]),q[1]]))
 settingsTools();tool('Add','Add List',()=>addList());tool('Check','Test All Lists',()=>testAll(all.filter(([k,l])=>listOn(k,l)).map(([kind,l])=>({id:kind+l.id,name:l.name,kind,l})),r=>test(r.kind,r.l),testedLists))
 tool('Refresh','Sync Lists',async()=>{await callApp('movie','POST','command',{body:{name:'ImportListSync'}});note('Sync started. Follow it in System → Tasks.')});tool('View','Discover',()=>go('Discover'))
 $('panel').append(el('h1','Import Lists'),el('p','New titles on these lists come to the library by themselves.'+(found.waiting?' '+found.waiting+' titles are waiting to be added.':'')))
 for(const [kind,name] of libraryNames){
  const rows=kind==='movie'?films:series,cards=el('div','','cards')
  cards.append(...rows.map(l=>{
   const s=state.get(l.id)||{},key=kind+l.id
   return block('card',block('cardhead',raw(link(l.name,()=>listEditor(kind,l))),badge(listOn(kind,l)?'Enabled':'Disabled',listOn(kind,l)?'good':'')),
    block('cardbody',block('labels',raw(el('span',l.implementationName)),(kind==='movie'?l.enableAuto:l.enableAutomaticAdd)?badge('Automatic Add','good'):''),raw(el('small',profiles.get(String(l.qualityProfileId))||'')),el('small','Refresh: '+everyTime(l)),el('small','Last read: '+when(s.synced,'Never')+' • '+(s.titles||0)+' titles'),
     s.paused?badge('Paused after failures until '+when(s.paused),'bad'):'',testBadge(testedLists,key)),
    actions(button('Edit',()=>listEditor(kind,l)),button('Clone',()=>listEditor(kind,{...l,id:undefined,copy:true,name:l.name+' - Copy',fields:copied(l.fields)})),button('Test',async()=>{await test(kind,l);testedLists.set(key,'');await render();note(l.name+': Test passed')}),button('Sync',()=>change('list-sync',{id:l.id})),
     button('Remove',async()=>{if(!sure('list',l.name,'Its titles stay in the library.'))return;await callApp(kind,'DELETE','importlist/'+l.id);await finished('List removed. Its titles stay in the library.')})))
  }))
  $('panel').append(el('h2',name),rows.length?cards:el('p',kind==='movie'?'There are no lists for movies yet.':'There are no lists for series yet.'),actions(button(kind==='movie'?'Add Movie List':'Add Series List',()=>addList(undefined,kind)),...rows.length?[button(kind==='movie'?'Manage Movie Lists':'Manage Series Lists',()=>manageLists(kind))]:[]))
 }
 const kept=[['disabled','Disabled'],['logOnly','Log Only']],label=policy.tags.find(t=>t.id===policy.series.listSyncTag)?.label||''
 const f=settingsForm('listoptions',[['movie','Clean Library Level for Movies',policy.movie.listSyncLevel,[...kept,['keepAndUnmonitor','Keep and Unmonitor Movie'],['removeAndKeep','Remove Movie and Keep Files'],['removeAndDelete','Remove Movie and Delete Files']],false,{help:'What happens to movies in the library that are on none of the lists'}],
  ['series','Clean Library Level for Series',policy.series.listSyncLevel,[...kept,['keepAndUnmonitor','Keep and Unmonitor Series'],['keepAndTag','Keep and Tag Series']],false,{help:'What happens to series in the library that are on none of the lists'}],
  ['tag','List Sync Tag',label,'text',false,{help:'What such series are tagged with'}]],async d=>{
  if(/^remove/.test(d.movie)&&d.movie!==policy.movie.listSyncLevel&&!confirm('Movies that are on none of your lists will leave the library'+(d.movie==='removeAndDelete'?', with their files':'')+'. This includes movies that you added by hand. Continue?'))return false
  const tag=d.series==='keepAndTag'?(await tagNumbers('series',d.tag))[0]||0:policy.series.listSyncTag||0
  await api('save-list-policy',{body:JSON.stringify({movie:{listSyncLevel:d.movie},series:{listSyncLevel:d.series,listSyncTag:tag}})})
 })
 suggestTags(f.elements.tag,policy.tags.map(t=>t.label));showWhen(f,{tag:d=>d.series==='keepAndTag'})
 const warn=()=>liveLines(f.elements.movie.closest('label'),/^remove/.test(f.elements.movie.value)?[['If your lists come back empty, this can clear the whole library.'+(f.elements.movie.value==='removeAndDelete'?' Deleted files go to the Recycle Bin.':''),true]]:[])
 f.addEventListener('change',warn);warn()
 $('panel').append(el('h2','Options'),el('p','A title counts as gone only after every list was read successfully. It doesn’t matter how the title came to the library.'),f)
 $('results').append(el('h2','Import List Exclusions'),el('p','Lists never add these titles.'),el('h3','Movies'),...exclusionTable('movie',noFilms),el('h3','Series'),...exclusionTable('series',noSeries))
}
