// What people asked for on the request page, and who may ask. Slayarr's own: the originals leave this to Seerr or Ombi.
let openRequests=0
const requestStates={pending:['Waiting',''],approved:['Approved','blue'],downloading:['Downloading','blue'],partial:['Partly available','blue'],available:['Available','good'],resolved:['Resolved','good'],declined:['Declined','bad']}
const problemNames={video:'Picture',audio:'Sound',subtitles:'Subtitles',other:'Other problem'}
const seasonLabel=n=>n===0?'Specials':'Season '+n
// The number of open requests stands in the menu.
function markRequests(){
 const a=[...$('nav').querySelectorAll('a')].find(a=>a.getAttribute('href')==='#Requests')
 if(!a)return
 a.querySelector('.badge')?.remove()
 if(openRequests)a.append(badge(openRequests,'navcount'))
}
async function countRequests(){try{openRequests=(await api('requests',{count:1})).pending;markRequests()}catch{/* the next change tries again */}}
function requested(r){
 const part=r.season!==null?seasonLabel(r.season)+(r.episode!==null?' episode '+r.episode:''):r.seasons.map(seasonLabel).join(', ')
 return [{add:r.kind==='series'?'New series or seasons':'New movie',fix:problemNames[r.problem],upgrade:'Better quality'+(r.profile?': '+profileName(r.profile):'')}[r.action],part].filter(Boolean).join(' · ')
}
const replyField=label=>['reply',label+' (optional)','','text',false,{help:'Shown to the person who asked'}]
function answer(r,decision,title,label,fields,...text){
 const f=form([...fields,replyField('Reply')],label,d=>change('decide-request',{id:r.id,decision,...d}))
 popup(title,...text.map(t=>el('p',t)),f);return f
}
async function approveRequest(r){
 // The administrator chooses where a title goes that Slayarr doesn't have yet, also when it comes with a report.
 if(!r.item)return takeIn(r)
 if(r.action==='upgrade')return answer(r,'approve','Better quality for '+r.title,'Approve',[['profile','Quality profile',r.profile||1080,qualities]],'The '+(r.kind==='series'?'series':'movie')+' gets this profile, and Slayarr looks for a better file. The present one stays until then.')
 // More of what is in the library already goes where the rest is.
 return answer(r,'approve','Approve '+r.title,'Approve',[])
}
async function takeIn(r){
 const report=r.action!=='add',film=r.kind==='movie',all=await api('request-defaults',film?{}:{tmdb:r.tmdb}),of=type=>all[type==='anime'?type:r.kind],own=of(all.type)
 const f=answer(r,r.action==='fix'?'replace':'approve','Approve '+r.title,'Approve',[['profile','Quality profile',r.profile||own.profile,qualities],['root','Root folder',own.folder??'',own.roots],...film?[]:[['type','Series type',all.type,[['standard','Standard'],['anime','Anime'],['daily','Daily']],false,{help:'Recognised from TMDB. Another type brings its own folder and profile.'}]]],...report?['Slayarr does not have this title yet. It adds it and looks for '+(r.action==='fix'?'another file':'a better file')+'. A file outside its own folders stays where it is.']:[])
 // The person may still choose another folder or profile after the type.
 if(!film)f.elements.type.addEventListener('change',()=>{const own=of(f.elements.type.value);f.elements.root.value=own.folder??'';f.elements.profile.value=r.profile||own.profile})
}
const replaceFile=r=>answer(r,'replace','Replace '+r.title,'Replace file',[],'The present file goes to the recycle bin, its release is blocked if Slayarr downloaded it, and Slayarr looks for another one.')
const canDownload=x=>Boolean(x.download&&x.download<=new Date().toISOString().slice(0,10))
function releaseWords({state,release:x}){
 const from=canDownload(x)?'Can be downloaded now':x.download?'Can '+(x.estimated?'probably ':'')+'be downloaded from '+x.download:'Not out yet, without a known date'
 return from+(state==='approved'&&!x.automatic?'. Waits for you.':'')
}
async function requestsPage(gen){
 const {items,pending}=await api('requests');if(gen!==seq)return
 openRequests=pending;markRequests()
 tool('Refresh','Refresh',render);tool('View','Request Page',()=>window.open(BASE+'/requests'));tool('Person','Users',()=>go('Users'))
 if(!items.length)return empty('No requests','People with an account ask for titles on the request page. Add them under Users.',button('Users',()=>go('Users'),'primary'))
 table(['Title','Request','By','Date','Status','Actions'],items,r=>{
  const title=block('rowtext',r.item?titleLink({id:r.item,kind:r.kind,title:r.title}):el('span',r.title),el('small',r.year))
  const what=block('rowtext',el('span',requested(r)));if(r.note)what.append(el('small','“'+r.note+'”'));if(r.reply)what.append(el('small','Reply: '+r.reply))
  const [text,cls]=requestStates[r.state]||[r.state,'']
  const decline=button('Decline',()=>answer(r,'decline','Decline '+r.title,'Decline',[]))
  // Approved, but the settings leave the download to an administrator.
  const waits=r.state==='approved'&&r.release&&!r.release.automatic
  if(r.release&&['pending','approved'].includes(r.state))what.append(el('small',releaseWords(r)))
  const choices=r.state!=='pending'?[...waits?[button(canDownload(r.release)?'Download':'Download at Release',()=>change('download-request',{id:r.id}),'primary')]:[],button('Remove',()=>leave('request for',r.title,'delete-request',{id:r.id},'The title stays in the library.'))]
   :r.action==='fix'?[r.item?button('Replace File',()=>replaceFile(r)):button('Approve',()=>takeIn(r),'primary'),button('Resolve',()=>answer(r,'resolve','Resolve '+r.title,'Resolve',[],'Closes the request without touching the file.')),decline]
   :[button('Approve',()=>approveRequest(r),'primary'),decline]
  return [title,what,r.person||'Administrator',when(new Date(r.created*1000).toISOString()),badge(text,cls),actions(...choices)]
 })
}
const autoHelp='New titles, repairs and better quality. A reported file goes to the recycle bin and Slayarr looks for another one. Better quality without a chosen profile still waits for an administrator.'
const roleNames={server:'As on the media server',admin:'Administrator',user:'May only ask for titles'}
// Limits of one person, or of everybody who has none of their own.
const limitFields=(before,now,empty)=>[['movies','Movie limit','Movies that a person can ask for'],['seasons','Season limit','Seasons of series that a person can ask for'],['lookups','TMDB lookups per hour','Searches, lists and titles that TMDB is asked for. What Slayarr remembers is free. One search needs two']].map(([name,label,help])=>[before+name,label,now[name]??'','number',false,{help:help+'. Empty is '+empty+', 0 is no limit.'}])
// Who somebody is on each connected server. One that can't be asked keeps the link as it is.
async function linkFields(p){
 const {servers}=await api('media-server'),plain=id=>id.replaceAll('-','').toLowerCase()
 return Promise.all(servers.map(async({kind,name})=>{
  const label=serverNames[kind]+' account',held=p?.links.find(l=>l.kind===kind)?.subject
  let members;try{({members}=await api('media-server-people',{kind}))}catch(e){return {kind,warning:label+': '+e.message+' The link stays as it is.'}}
  // Whoever the plugin joined to this account is the same person.
  const own=held??(kind==='jellyfin'&&p?.jellyfin?members.find(m=>plain(m.subject)===plain(p.jellyfin))?.subject:undefined)??''
  // The plugin may belong to another server. Its ID then has the field of its own.
  if(kind==='jellyfin'&&p?.jellyfin&&!own)return {kind}
  const free=members.filter(m=>m.subject===own||m.account===null).map(m=>[m.subject,m.name])
  if(own&&!free.some(([id])=>id===own))free.push([own,'No longer on the server'])
  return {kind,field:['link_'+kind,label,own,[['','None'],...free],false,{help:'Who this person is on '+name+'. People linked with another user are left out.'}]}
 }))
}
async function editPerson(p){
 const links=await linkFields(p),warnings=links.filter(l=>l.warning).map(l=>el('p',l.warning,'warning'))
 const roles=Object.entries(roleNames).filter(([k])=>k!=='server'||p?.linked),role=p?.role||'user',labels=(await api('tag-uses')).map(t=>t.title)
 const password=p?.linked&&!p.password?'Password at Slayarr (blank for none)':p?.password?'New password (blank keeps the present one)':'Password'
 const f=form([
  ['name','Name',p?.name||'','text',true],
  ['password',password,'','password',false,{help:'Not needed '+(links.length?'with an account from a media server. The first link replaces the password of anyone but an administrator, unless you enter a new one here':'with a Jellyfin user ID')+'. A new password signs this person out everywhere.'}],
  ['role','Permissions',role,roles],
  ['tags','Tags',p?.tags||'','text',false,{help:'Titles get these when a request for them is approved. '+(p?'':'Left empty, a tag is made from the name.')}],
  ...links.flatMap(l=>l.field?[l.field]:[]),
  ...p?.links.some(l=>l.kind==='jellyfin')||links.some(l=>l.kind==='jellyfin'&&l.field)?[]:[['jellyfin','Jellyfin user ID',p?.jellyfin||'','text',false,{help:'Joins this account to a user of Jellyfin or a server like it. The plugin fills it in for new people.'}]],
  ['auto','Approve requests at once',Number(p?.auto||0),addYes,false,{help:autoHelp}],
  ['enabled','May sign in',Number(p?.enabled??1),addYes],
  ...limitFields('',p||{},'as in Request Settings')
 ],'Save',d=>change('save-person',{...p&&{id:p.id},...d}))
 popup(p?'Edit '+p.name:'Add User',...warnings,asking(f));suggestTags(f.elements.tags,labels)
}
// Many users at once, in the select mode that the library has, too.
const userKey=p=>'user:'+p.id,usersCount=rows=>rows.length+(rows.length===1?' user':' users'),userIds=rows=>rows.map(p=>p.id).join()
const userNames=rows=>raw(block('messages',...rows.map(p=>el('span',p.name))))
function editUsers(rows){
 const yes=[sameChoice,['1','Yes'],['0','No']],roles=Object.entries(roleNames).filter(([k])=>k!=='server'||rows.every(p=>p.linked))
 popup('Edit Selected Users',el('p',usersCount(rows)+' selected'),userNames(rows),asking(form([
  ['role','Permissions','',[sameChoice,...roles]],
  ['auto','Approve requests at once','',yes,false,{help:autoHelp}],
  ['enabled','May sign in','',yes]
 ],'Apply Changes',async d=>{
  if(!Object.values(d).some(Boolean))return $('modal').close()
  await api('edit-people',{ids:userIds(rows),...d});await finished('Updated '+usersCount(rows))
 })))
}
async function tagUsers(rows){
 applyTagsWindow(rows.map(p=>p.tags),(await api('tag-uses')).map(t=>t.title),'users',async d=>{
  await api('edit-people',{ids:userIds(rows),tags:d.tags,how:d.how});await finished('Tags of '+usersCount(rows)+' changed')
 },el('p','Titles get these when a request for them is approved.'),userNames(rows))
}
function deleteUsers(rows){
 popup('Delete Selected Users',el('p','Delete '+usersCount(rows)+'?'),userNames(rows),el('p','Their requests go too. Titles stay in the library.'),actions(button('Delete',async()=>{
  await api('delete-people',{ids:userIds(rows)});await finished('Deleted '+usersCount(rows))
 },'danger'),button('Cancel',()=>$('modal').close())))
}
function userBar(selected){
 const count=el('strong','','pickcount'),buttons=[button('Edit',()=>editUsers(selected())),button('Set Tags',()=>tagUsers(selected())),button('Delete',()=>deleteUsers(selected()),'danger')]
 return {bar:block('selectbar pickbar',...buttons,count),mark(){const all=selected();count.textContent=usersCount(all)+' selected';for(const b of buttons)b.disabled=!all.length}}
}
async function peoplePage(gen){
 const [people,{servers,ready}]=await Promise.all([api('people'),api('media-server')]);if(gen!==seq)return
 $('panel').append(el('h2','Users'),el('p','Administrators reach everything. Everyone else reaches the request page, at the same address as this one.'))
 if(!ready)return needsAccount()
 tool('Add','Add User',()=>editPerson());tool('View','Request Page',()=>window.open(BASE+'/requests'));tool('Link','Media Server',()=>go('Media Server'))
 if(!people.length)return empty('No users yet','Add an account for everyone who may ask for titles, or let them sign in with their account from a media server.',button('Add a user',()=>editPerson(),'primary'))
 const from=p=>[...p.links.map(l=>servers.find(s=>s.kind===l.kind)?.name+' ('+serverNames[l.kind]+')'),p.password?'Slayarr':'',p.jellyfin&&!p.links.some(l=>l.kind==='jellyfin')?'Jellyfin plugin':''].filter(Boolean).join(' and ')||'No way to sign in'
 const users=people.map(p=>({...p,title:p.name})),known=new Set(users.map(userKey));for(const key of [...chosen])if(!known.has(key))chosen.delete(key)
 const picks=makePicks(chosen,userKey),bar=selectMode?userBar(()=>users.filter(picks.has)):null
 tool('Edit',selectMode?'Stop Selecting':'Edit Users',async()=>{selectMode=!selectMode;chosen.clear();const y=scrollY;await render();scrollTo(0,y)},selectMode?'on':'')
 let allTool
 if(selectMode){tool('Check','Select All',()=>{picks.all(users,!users.every(picks.has));draw()});allTool=$('tools').lastElementChild}
 const mark=()=>{bar?.mark();if(allTool)allTool.title=allTool.lastChild.textContent=tr(users.every(picks.has)?'Unselect All':'Select All')}
 // A button that ends its work is enabled again, so this comes after it as well.
 picks.changed=()=>{mark();setTimeout(mark)}
 const cells={
  name:[p=>p.name,true],permissions:[p=>p.admin?badge('Administrator','blue'):'May only ask'],tags:[p=>p.tags,true],from:[from],requests:[p=>p.requests],
  approval:[p=>p.auto||p.admin?'Approved at once':'Wait for approval'],status:[p=>p.able||p.enabled&&p.jellyfin?badge('Active','good'):badge('Closed')],
  actions:[p=>actions(button('Edit',()=>editPerson(p)),button('Remove',()=>leave('user',p.name,'delete-person',{id:p.id},'Their requests go too. Titles stay in the library.')))]
 }
 const columns=[['name','Name'],['permissions','Permissions'],['tags','Tags'],['from','Signs in with'],['requests','Requests'],['approval','Approval'],['status','Status'],['actions','Actions']]
 const draw=()=>{
  $('results').replaceChildren()
  listTable({columns,choice:{arranged:columns.map(([key])=>[key,!selectMode||key!=='actions'])},cells,rows:users,picks:selectMode?picks:undefined,titled:'name'})
 }
 draw();if(bar)$('paging').append(bar.bar)
}
async function requestSettings(gen){
 const d=await api('request-defaults');if(gen!==seq)return
 $('panel').append(el('h2','Request Settings'),el('p','Where requested titles go. You can choose something else when you approve one. Slayarr recognises anime by itself, and Add Series suggests the same folder and profile for it.'))
 const fields=(kind,name,none)=>[name,[kind+'_profile','Quality profile',d[kind].profile,qualities],[kind+'_root','Root folder',d[kind].root??'',[['',none],...d[kind].roots]],...'release' in d[kind]?[[kind+'_release','When it comes out',Number(d[kind].release),[['1','Download it at release'],['0','Wait for an administrator']],false,{help:(kind==='movie'?'For approved movies that can’t be downloaded yet.':'For approved episodes that are not out yet, also of anime.')+' If they wait, start the download under Requests. This counts from the next approval on.'}]]:[]]
 $('results').append(form([...fields('movie','Movies','Automatic: the one named Movies or Films'),...fields('series','Series','Automatic: the one named TV, Shows or Series'),...fields('anime','Anime Series','Automatic: the one named Anime, or that of other series'),'Limits for each person',...limitFields('limit_',d.limits,'no limit'),['limit_days','Days that count',d.limits.days,'number',true,{help:'Movie and season limits are for this many days, up to 180. Declined requests, repairs and better quality don’t count, and administrators have no limits. Users can have other limits, under Users.'}]],'Save',d=>change('save-request-defaults',d)),
  el('h2','Jellyfin and other apps'),el('p',(d.key?'A request key is set.':'No request key is set.')+' With one, a plugin can show titles and send requests for its own users. The key opens nothing else in Slayarr.'),
  el('p','The plugin needs this address: '+location.origin+BASE+'/api/slayarr/v1/requests'),
  actions(button('Generate Request Key',()=>requestKey(d.key)),d.key?button('Turn off',()=>{if(confirm('Turn off the request key? Apps that use it lose their access.'))return change('request-key',{action:'off'})}):''))
}
async function requestKey(had){
 if(had&&!confirm('Replace the request key? Apps with the old key lose their access until you give them the new one.'))return
 const {key}=await api('request-key',{action:'new'}),x=el('input');await render()
 x.value=key;x.readOnly=true;x.ariaLabel='Request key';x.onfocus=()=>x.select()
 popup('New Request Key',el('p','Copy the key now. It is not shown again.'),raw(x),actions(button('Copy',()=>copyText(key,'the request key'),'primary'),button('Close',()=>$('modal').close())))
}
