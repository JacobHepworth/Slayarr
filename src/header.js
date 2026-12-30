// What stands around every page: the menu of tools and actions, the shortcuts, the counts in the side menu, what tasks
// say while they run, and the windows for a lost connection and a new version.
let pageVersion='',signsIn=false
const menuAction=(glyph,name,fn)=>{const b=button(name,fn,'act',glyph);b.role='menuitem';return b}
function headerActions(){
 return [menuAction('Search','Test Parsing',parseWindow),menuAction('Add','Manual Import',()=>go('Manual Import')),el('hr'),menuAction('Info','Keyboard Shortcuts',shortcutsWindow),el('hr'),menuAction('Refresh','Restart',restartSlayarr),
  ...signsIn?[el('hr'),menuAction('Back','Log Out',()=>{if(mayLeave())location.replace(BASE+'/logout')})]:[]]
}
function shortcutsWindow(){
 const mod=/mac|iphone|ipad/i.test(navigator.platform||'')?'cmd':'ctrl',list=el('dl','','shortcuts')
 for(const [keys,name] of [['?','Open This Window'],['Esc','Close Current Window'],['Enter','Accept Confirmation'],['s','Focus Search Box'],[mod+' + s','Save Settings'],[mod+' + home','Library: Scroll Top'],[mod+' + end','Library: Scroll Bottom'],['→','Movie or Series: Next Title'],['←','Movie or Series: Previous Title']]){
  const key=el('dt');key.append(raw(el('kbd',keys)));list.append(key,el('dd',name))
 }
 popup('Keyboard Shortcuts',list,actions(button('Close',()=>$('modal').close(),'primary')))
}
async function restartSlayarr(){
 if(!confirm('Restart Slayarr? What is running now ends first. This page comes back by itself.')||!mayLeave())return
 const steps=stepList('Restart','Reload');popup('Restart',steps.list);steps.go(0)
 await api('restart');await restarted();steps.go(1);location.reload()
}

// How many downloads and problems there are. The worst of them gives the colour.
let signs={queue:{},health:{}},signsBusy=false,signsAgain=false,signsHealth=true
function signOf(which){
 const {count=0,errors,warnings}=signs[which],n=raw(badge(count?String(count):'',errors?'bad':warnings?'warn':'blue'));n.classList.add('sign');n.dataset.sign=which;n.hidden=!count
 n.role='img';n.title=n.ariaLabel=count+' '+tr(which==='queue'?count===1?'download in the queue':'downloads in the queue':count===1?'problem':'problems');return n
}
// Beside its page when that is in the menu, and beside the group otherwise.
const signPages={Queue:'queue',Status:'health'},signGroups={Activity:'queue',System:'health'}
const signBeside=(name,open)=>{const which=signPages[name]||!open&&signGroups[name];return which?signOf(which):''}
function drawSigns(){for(const n of document.querySelectorAll('[data-sign]'))n.replaceWith(signOf(n.dataset.sign))}
// The Status page has just read them.
function countProblems(rows){signs.health={count:rows.length,errors:rows.some(x=>x.type==='error'),warnings:rows.some(x=>x.type==='warning')};drawSigns()}
// News of these may change the checks. They look at disks, so other news leaves them alone.
const healthNews=['health','task','indexer','downloadclient','rootfolder','importlist','notification'],signNews=['queue','command','commands',...healthNews]
async function readSigns(health=true){
 signsHealth||=health
 if(signsBusy){signsAgain=true;return}
 signsBusy=true;const checks=signsHealth;signsHealth=false
 try{
  const d=await api('signs',{health:Number(checks)});signs={queue:d.queue,health:d.health||signs.health}
  drawSigns();tellTasks(d.tasks)
 }catch{signsHealth||=checks/* the next change tries again */}
 signsBusy=false
 if(signsAgain){signsAgain=false;setTimeout(()=>readSigns(false),1000)}
}
// What tasks say, the newest first. A task that has ended says so for a moment. What ended before the page opened is no news.
let toldTasks
function tellTasks(rows){
 const first=!toldTasks;toldTasks||=new Map()
 for(const x of [...rows].sort((a,b)=>a.id-b.id)){
  const state=x.status+x.message;if(x.status==='queued'||toldTasks.get(x.id)===state)continue
  toldTasks.set(x.id,state)
  const running=runningCommand(x),bad=!running&&x.status!=='completed',old=[...$('messages').children].find(n=>n.dataset.task===String(x.id));if(first&&!running)continue
  const n=block('taskmessage '+(running?'busy':bad?'bad':'good')),mark=icon(running?'Refresh':bad?'Warn':'Check');if(running)mark.setAttribute('class','turning')
  n.dataset.task=x.id;n.role=bad?'alert':'status';n.append(mark,block('',commandName({...x,priority:'normal',clientUserAgent:''}),raw(el('small',x.message))))
  if(old)old.replaceWith(n);else $('messages').prepend(n)
  if(!running)setTimeout(()=>n.remove(),bad?10000:4000)
 }
 // The end of a task can go by unseen while there is no connection.
 for(const n of [...$('messages').children])if(n.classList.contains('busy')&&!rows.some(x=>String(x.id)===n.dataset.task))n.remove()
}

// Both windows end with a reload, because the page no longer fits what is behind it. Neither takes the place of a window
// in which somebody may be typing.
let lostSince=0,lostWindow=false
function reloadWindow(title,...nodes){popup(title,...nodes);$('modal').onclose=()=>{$('modal').onclose=null;location.reload()}}
function connectionLost(){
 if(lostWindow||$('modal').open)return
 lostWindow=true;reloadWindow('Connection Lost',el('p','Slayarr does not answer any more. This page keeps trying to connect by itself, or you can reload it.'),actions(button('Reload',()=>$('modal').close(),'primary')))
}
async function connectedAgain(){
 lostSince=0;if(lostWindow){lostWindow=false;$('modal').onclose=null;$('modal').close()}
 readSigns()
 let now;try{now=(await api('initialize.json')).version}catch{return}
 if(now&&pageVersion&&now!==pageVersion)updatedWindow(now)
}
async function updatedWindow(version){
 if($('modal').open)return setTimeout(()=>updatedWindow(version),1000)
 let all=[];try{all=(await api('updates')).versions}catch{/* the window does without them */}
 // Everything since the version that this page came from.
 const from=Math.max(0,all.findIndex(v=>v.version===version)),to=all.findIndex(v=>v.version===pageVersion),since=all.slice(from,to<0?undefined:Math.max(to,from+1)),of=key=>since.flatMap(v=>v.changes?.[key]||[]),changes=changeLists({new:of('new'),fixed:of('fixed')})
 if($('modal').open)return updatedWindow(version)
 reloadWindow('Slayarr Updated',el('p','Slayarr has been updated to version '+version+'. Reload this page to get the latest changes.'),...changes.length?[el('h3','What’s New'),...changes]:[el('p','Maintenance Release')],
  actions(button('Recent Changes',()=>{location.hash='#Updates';$('modal').close()}),button('Reload',()=>$('modal').close(),'primary')))
}
function startHeader(){
 const b=$('actions'),below=menuBelow(b,headerActions);document.body.append(below.menu);b.onclick=()=>below.open()
 $('skip').onclick=e=>{e.preventDefault();const a=document.querySelector('article');a.tabIndex=-1;a.focus()}
 document.addEventListener('keydown',e=>{
  if(e.key!=='?'||e.altKey||e.ctrlKey||e.metaKey||$('modal').open||e.target.closest?.('input,select,textarea,[contenteditable]'))return
  e.preventDefault();shortcutsWindow()
 })
}
