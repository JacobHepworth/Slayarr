// The bell in the header: what happened, newest first. Messages to other services are connections, under Connect.
let bellNews={items:[],unread:0,events:[]}
const bellGlyphs={request:'Requests',grab:'Download',download:'Library',manual:'Warn',health:'Warn',restored:'Info',update:'Info',added:'Library',deleted:'Delete',rename:'Edit',fileDeleted:'Delete'}
let bellList
async function readBell(){try{bellNews=await api('bell');drawBell()}catch{/* the next change tries again */}}
function bellRow(i){
 const words=block('rowtext',raw(el('strong',i.title+(i.count>1?' ('+i.count+')':''))),raw(el('span',i.message)),raw(el('small',when(i.date))))
 const to=i.link?el('a'):block('');to.append(icon(bellGlyphs[i.event]),words);to.classList.add('bellitem')
 if(i.link){to.href='#'+i.link;to.onclick=()=>bellList.hidePopover()}
 const remove=button('✕',async()=>{await api('bell-clear',{id:i.id});await readBell()},'bellremove');remove.title=remove.ariaLabel='Remove '+i.title
 return block('bellrow'+(i.seen?'':' new'),to,remove)
}
function drawBell(){
 const {items,unread}=bellNews,count=$('bellcount')
 count.hidden=!unread;count.textContent=unread>99?'99+':unread
 $('bell').title=$('bell').ariaLabel='Notifications'+(unread?', '+unread+' new':'')
 if(!bellList.matches(':popover-open'))return
 bellList.replaceChildren(block('bellhead',el('h2','Notifications'),items.length?button('Clear all',async()=>{await api('bell-clear');await readBell()}):''),
  block('bellrows',...items.length?items.map(bellRow):[el('p','Nothing new')]),
  block('bellfoot',button('Choose updates',()=>{bellList.hidePopover();chooseBell()}),button('Send to other services',()=>{bellList.hidePopover();return go('Connect')})))
}
function chooseBell(){
 const boxes=bellNews.events.map(e=>{const x=el('input'),l=el('label',e.label);x.type='checkbox';x.name=e.name;x.checked=e.on;l.prepend(x);return [e.name,x,l]})
 const f=form([],'Save',async()=>{await api('bell-events',{events:boxes.filter(([,x])=>x.checked).map(([name])=>name).join(',')});$('modal').close();await readBell()})
 f.prepend(block('checks',...boxes.map(b=>b[2])))
 popup('Choose updates',el('p','What the bell shows from now on.'),asking(f))
}
async function openBell(){
 if(bellList.matches(':popover-open'))return bellList.hidePopover()
 const at=$('bell').getBoundingClientRect();bellList.style.top=Math.max(at.bottom,document.querySelector('header').getBoundingClientRect().bottom)+'px';bellList.style.right=Math.max(8,Math.min(innerWidth-at.right,innerWidth-380))+'px'
 bellList.showPopover();drawBell();await readBell()
 // New ones stay marked while the list is open.
 const fresh=bellNews.items.filter(i=>!i.seen).map(i=>i.id)
 if(fresh.length)await api('bell-seen',{ids:fresh.join(',')})
}
function startBell(){
 bellList=block('menu');bellList.id='belllist';bellList.popover='manual';bellList.role='dialog';bellList.ariaLabel='Notifications'
 bellList.onkeydown=e=>{if(e.key==='Escape'){bellList.hidePopover();$('bell').focus()}}
 document.querySelector('header').append(bellList)
 $('bell').prepend(icon('Bell'));$('bell').onclick=()=>run(openBell)
}
