// Signing in, the first account, forgotten passwords, and accounts that come from a media server.
const serverNames={jellyfin:'Jellyfin',plex:'Plex'}
const remember=['rememberMe','Remember me','true',[['true','Until you log out'],['','Until the browser closes']]]
const newPassword=(name,label)=>[name,label,'','password',true]
const plexAnswer=()=>new URLSearchParams(location.search).get('plex')
function elsewhere(text,path){const a=el('a',text,'button');a.href=BASE+path;return a}
// Another site sends people back to the first page. A link from a message was meant for another one.
function away(text,path){const a=elsewhere(text,path);a.onclick=()=>{sessionStorage.after=location.hash};return a}
function backToPage(){
 const after=sessionStorage.after;delete sessionStorage.after
 if(after&&!location.hash)history.replaceState(null,'',BASE+'/'+location.search+after)
}
async function entered(){
 if(/\/login$/.test(location.pathname))history.replaceState(null,'',BASE+'/')
 $('modal').close();await render()
}
// What the sign-in window has to say, once.
let signInNews=''
// `v` is what the server says to somebody who is not signed in.
function unlock(v){
 if(new URLSearchParams(location.search).has('ssoFailed'))signInNews='Unable to sign in with your identity provider.'
 if(plexAnswer()==='failed')signInNews='Unable to sign in with Plex. An administrator finds the reason under System → Events.'
 if($('modal').open)$('modal').close()
 if(v.first&&(!v.account||plexAnswer()==='signed'))firstAccount(v)
 else{
  const other=[]
  if(v.servers?.includes('plex'))other.push(away('Sign in with Plex','/login/plex?rememberMe=true'))
  if(v.sso)other.push(away('Sign in with '+v.sso,'/login/sso?rememberMe=true'))
  if(v.first)other.push(button('Create the administrator’s account',()=>firstAccount(v)))
  else other.push(button('Forgot password',forgotPassword))
  const hint=v.servers?.includes('jellyfin')?[el('p','Your Jellyfin account works here too.')]:[]
  if(signInNews)hint.unshift(el('p',signInNews,'warning'))
  popup('Sign in to Slayarr',...hint,form([['username','Username','','text',true],['password','Password','','password',true],remember],'Sign in',async d=>{await api('login',d);await entered()}),actions(...other))
 }
 signInNews=''
}
// As in Sonarr, the code goes to the log, which only the owner can read.
async function forgotPassword(){
 await api('reset-password/request')
 popup('Set a new password',el('p','The log of Slayarr’s container now has a code that works once, within 15 minutes. A name that nobody has yet creates a new administrator.'),form([['username','Username','','text',true],['token','Code from the log','','text',true],newPassword('password','New password'),newPassword('passwordConfirmation','Repeat the new password')],'Set password',async d=>{
  await api('reset-password',d)
  signInNews='Password set. Sign in with it now.';await render()
 }))
}
// The fields that say who somebody is on a server like Jellyfin.
const serverFields=kind=>[['address','Address of '+serverNames[kind],'','text',true,{help:'As Slayarr reaches it, for example http://192.168.1.10:8096'}],['username','Administrator there','','text',true],['password','Password there','','password',true,{help:'Used once. Slayarr keeps an API key of its own instead.'}]]
async function ownServers(){const d=await api('plex-servers');return {fields:[['server','Server',d.servers[0][0],d.servers]],name:d.name}}
// `kept` holds the form of each kind, so that choosing another one loses nothing that was typed.
async function firstAccount(v,kind=plexAnswer()==='signed'?'plex':'',kept={forms:{}}){
 const code=v.first.code?[['code','Code from the log','','password',true,{help:'It is in the log of Slayarr’s container. The access token of an earlier version works too.'}]]:[]
 const how=el('label','Who administers Slayarr?'),done=d=>api('setup',{...d,kind}).then(async v=>{const first=v.setup&&page==='Dashboard';await entered();if(first)go('Setup');else if(kind)go('Media Server')})
 how.append(select([['','A new account'],...Object.entries(serverNames).map(([k,name])=>[k,'My '+name+' account'])],kind,k=>firstAccount(v,k,kept)))
 const intro=[...signInNews?[el('p',signInNews,'warning')]:[],el('p','Create the administrator’s account. From then on, everyone signs in.'),how]
 const other=v.sso?[actions(elsewhere('Sign in with '+v.sso,'/login/sso?rememberMe=true'))]:[]
 const entry=fields=>{
  const f=kept.forms[kind]??=form([...code,...fields,remember],'Create account',done)
  // Every kind asks for these two.
  for(const name of ['code','rememberMe'])if(kept.last?.elements[name])f.elements[name].value=kept.last.elements[name].value
  return kept.last=f
 }
 if(kind!=='plex')return popup('Welcome to Slayarr',...intro,entry(kind?serverFields(kind):[['username','Username','','text',true],newPassword('password','Password'),newPassword('again','Repeat the password')]),...other)
 if(plexAnswer()!=='signed')return popup('Welcome to Slayarr',...intro,actions(elsewhere('Sign in with Plex','/login/plex?for=setup')),...other)
 try{
  const own=kept.own??=await ownServers()
  popup('Welcome to Slayarr',...intro,el('p','Signed in with Plex as '+own.name+'.'),entry(own.fields),...other)
 }catch(e){popup('Welcome to Slayarr',...intro,actions(elsewhere('Sign in with Plex','/login/plex?for=setup')),...other);note(e.message,true)}
}
const needsAccount=()=>empty('No accounts yet','Create the administrator’s account first. From then on, everyone signs in.',button('Create account',()=>firstAccount({first:{}}),'primary'))

// The server whose people the page shows, while there are two.
let shownServer=''
const connect=(kind,d)=>{shownServer=kind;return change('connect-media-server',{...d,kind})}
function connectServer(kind){
 popup('Connect '+serverNames[kind],form(serverFields(kind),'Connect',d=>connect(kind,d)))
}
async function connectPlex(){
 const own=await ownServers()
 popup('Connect Plex',el('p','Signed in with Plex as '+own.name+'.'),form(own.fields,'Connect',d=>connect('plex',d)))
}
const chooseServer=()=>popup('Connect a Media Server',actions(button('Jellyfin',()=>connectServer('jellyfin')),elsewhere('Plex','/login/plex?for=connect')),el('p','Both can be connected at the same time. Another server of the same kind replaces the one before, and its people have to be linked again.'))
// Slayarr gives the plugin on the server its address and key. This says how that went, with a way to repeat it.
async function requestsTab(){
 const own=location.origin+BASE
 let tab;try{tab=await api('media-server-tab',{own})}catch(e){tab={state:'failed',text:e.message}}
 const again=()=>popup('Set Up Requests Tab',form([['address','Address of Slayarr',own,'text',true,{help:'As the media server reaches it, for example http://192.168.1.10:7879'}]],'Set up',async address=>{
  const v=await api('media-server-tab',{...address,force:1})
  if(v.state!=='ready')throw Error(v.text)
  $('modal').close();await render();note(v.text)
 }))
 return [el('h3','Requests Tab'),el('p',tab.text,tab.state==='failed'?'warning':''),...['failed','other'].includes(tab.state)?[actions(button('Set Up Requests Tab',again))]:[]]
}
async function mediaServerPage(gen){
 const {servers,ready}=await api('media-server');if(gen!==seq)return
 const server=servers.find(s=>s.kind===shownServer)??servers[0],kind=server?.kind
 $('panel').append(el('h2','Media Server'),el('p','People can sign in with their account from Jellyfin, Plex or both. Administrators there administer Slayarr, and everyone else reaches the request page.'))
 if(!ready)return needsAccount()
 if(plexAnswer()==='signed'){history.replaceState(null,'',BASE+'/#Media%20Server');run(connectPlex)}
 if(plexAnswer()==='failed'){history.replaceState(null,'',BASE+'/#Media%20Server');note('Unable to sign in with Plex. The reason is under System → Events.',true)}
 if(!server)return empty('No media server','Accounts of Slayarr’s own work without one.',button('Connect a Media Server',chooseServer,'primary'))
 tool('Refresh','Compare Now',render);tool('Link','Connect Another',chooseServer)
 tool('Delete','Disconnect',()=>{if(confirm('Disconnect '+server.name+'? People who have neither a password at Slayarr nor a link with another server can no longer sign in. Their accounts and requests stay.'))return change('disconnect-media-server',{kind})})
 if(servers.length>1)$('panel').append(actions(...servers.map(s=>{const b=button(serverNames[s.kind],()=>{shownServer=s.kind;return render()},s===server?'primary':'');b.ariaPressed=s===server;return b})))
 $('panel').append(el('p',[serverNames[server.kind],server.name,server.address].filter(Boolean).join(' · ')),form([
  ['newcomers','Let everyone on this server sign in',Number(server.newcomers),addYes,false,{help:'Otherwise only people you add below'}],
  ['inherit','Its administrators administer Slayarr',Number(server.inherit),addYes,false,{help:'You can still decide otherwise for each user'}]
 ],'Save',d=>change('save-media-server',{...d,kind})))
 const {members,accounts}=await api('media-server-people',{kind});if(gen!==seq)return
 const free=accounts.filter(a=>!a.linked),picks=new Map()
 $('panel').append(el('h3','People'),el('p','Linking an account keeps its requests and permissions. From then on its owner signs in with '+serverNames[server.kind]+', and only administrators keep their password at Slayarr as well. A link with another server stays.'))
 table(['Name','On the server','Account in Slayarr'],members,m=>{
  const own=accounts.find(a=>a.id===m.account)
  const pick=select([...own?[['','Linked with '+own.name],['none','Remove the link']]:[['','None'],['new','Add an account']],...free.map(a=>[a.id,'Link with '+a.name])],m.suggested??'')
  pick.ariaLabel='Account of '+m.name;picks.set(m.subject,pick)
  return [m.name,m.present?badge(m.admin?'Administrator':'User',m.admin?'blue':'good'):badge('Closed'),pick]
 })
 $('results').append(actions(button('Add Everyone',()=>{for(const m of members)if(m.present&&m.account===null&&!picks.get(m.subject).value)picks.get(m.subject).value='new'}),button('Save Accounts',()=>{
  const choices=Object.fromEntries([...picks].filter(([,x])=>x.value).map(([k,x])=>[k,x.value]))
  if(!Object.keys(choices).length)throw Error('Choose an account for somebody first')
  return change('link-accounts',{kind,choices:JSON.stringify(choices)})
 },'primary')))
 if(server.kind==='plex')return
 const tab=await requestsTab();if(gen!==seq)return
 $('results').append(...tab)
}
