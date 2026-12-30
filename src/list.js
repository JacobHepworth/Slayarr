// The list that every page uses: ticking rows, sorting, filters, columns and pages.
// What is ticked. With Shift, all rows from the last one that was ticked follow this one.
function makePicks(ids,idOf){
 let last
 const has=x=>ids.has(idOf(x)),all=(rows,on)=>{for(const x of rows)on?ids.add(idOf(x)):ids.delete(idOf(x))}
 return {ids,has,all,toggle(rows,x,on,range){
  const keys=rows.map(idOf),from=keys.indexOf(last),to=keys.indexOf(idOf(x))
  all(range&&from>=0?rows.slice(Math.min(from,to),Math.max(from,to)+1):[x],on);last=idOf(x)
 }}
}
// A long list has a place for each of its rows from the start, but only those near the window are filled, so that
// thousands of titles stay fast. `blank` makes a place, and `fill` puts row n into it or gives what replaces it.
// `where` tells the list of a page from that of a window.
const longLists={},firstRows=40
function longList(box,count,{blank,fill,where='page',view=''}){
 const at=location.hash+view,old=longLists[where],kept=old?.at===at?old:{rows:new Set(),height:0},done=new Set(),numbers=new Map(),nodes=Array.from({length:count},blank)
 old?.watch.disconnect()
 const me=longLists[where]={at,rows:new Set(),height:kept.height},measure=()=>{if(me.height)box.style.setProperty('--row',me.height+'px')}
 const show=n=>{
  if(n<0||n>=count||done.has(n))return nodes[n]
  done.add(n);const before=nodes[n],now=fill(n,before)||before;before.classList.remove('waiting')
  if(now!==before){nodes[n]=now;before.replaceWith(now);if(numbers.delete(before)){me.watch.unobserve(before);numbers.set(now,n);me.watch.observe(now)}}
  return now
 }
 me.watch=new IntersectionObserver(seen=>{
  for(const {target,isIntersecting} of seen){const n=numbers.get(target);if(n===undefined)continue;if(isIntersecting){me.rows.add(n);show(n)}else me.rows.delete(n)}
  // The places are as high as the rows, so that the page keeps its length.
  if(!me.height&&nodes[0]?.isConnected&&nodes[0].offsetHeight){me.height=nodes[0].offsetHeight;measure()}
 },{rootMargin:'1200px 0px'})
 measure();box.append(...nodes)
 // What was near the window before the list was drawn again is there at once.
 for(let n=0;n<Math.min(count,firstRows);n++)show(n);for(const n of kept.rows)show(n)
 nodes.forEach((node,n)=>{numbers.set(node,n);me.watch.observe(node)})
 return {show,get nodes(){return nodes},reach(n){for(let k=n;k<n+15;k++)show(k);nodes[n]?.scrollIntoView({block:'start'})}}
}
// The letters beside a list that is sorted by title. Each leads to its first title.
function letterBar(rows,list,{sort,down}){
 if(sort!=='sortTitle')return ''
 const first=new Map();rows.forEach((x,n)=>{const c=(x.sortTitle||x.title||'').charAt(0).toLowerCase(),key=c&&!isNaN(Number(c))?'#':c;if(key&&!first.has(key))first.set(key,n)})
 const order=[...first.keys()].sort();if(down)order.reverse()
 if(order.length<5)return ''
 const bar=el('nav','','letters');bar.ariaLabel='Letters'
 bar.append(...order.map(c=>raw(button(c.toUpperCase(),()=>{list.reach(first.get(c));list.reach(first.get(c))}))));return bar
}
// Draws `rows` under the columns that are shown. `all` holds the rows of the other pages, too, as far as they are known.
function listTable({columns,choice,cells,rows,all=rows,picks,sorted,context=choice,titled='sortTitle',target,long,filled}){
 const shown=choice.arranged.filter(c=>c[1]).map(c=>columns.find(h=>h[0]===c[0])),master=el('input'),boxes=[]
 const marks=()=>{master.checked=all.length>0&&all.every(picks.has);for(const [box,x] of boxes)box.checked=picks.has(x);picks.changed?.()}
 master.type='checkbox';master.ariaLabel='Select all';master.onchange=()=>{picks.all(all,master.checked);marks()}
 const heading=[...picks?[master]:[],...shown.map(c=>c[1])],build=x=>{
  const line=shown.map(([key])=>{const [show,name]=cells[key],v=show(x,context);return name?raw(v instanceof Node?v:el('span',v||'')):v??''})
  if(picks){
   const box=el('input');let range=false;box.type='checkbox';box.ariaLabel=x.title||'Select row'
   box.onclick=e=>{range=e.shiftKey};box.onchange=()=>{picks.toggle(all,x,box.checked,range);marks()}
   boxes.push([box,x]);line.unshift(box)
  }
  return line
 },view=table(heading,long?[]:rows,build,target),named=shown.findIndex(c=>c[0]===titled)+(picks?1:0),dress=line=>{if(shown.some(c=>c[0]===titled))line.cells[named].className='title'}
 let list
 if(long)list=longList(view.querySelector('tbody'),rows.length,{where:long,view:'table',blank:()=>{const line=el('tr','','waiting');line.append(el('td'));return line},fill(n,line){line.replaceChildren();dress(rowOf(line,heading,build(rows[n])));if(picks)boxes.at(-1)[0].checked=picks.has(rows[n]);filled?.(rows[n],line)}})
 else for(const line of view.querySelectorAll('tbody tr'))dress(line)
 if(picks)marks()
 const heads=[...view.querySelectorAll('th')].slice(picks?1:0)
 shown.forEach(([key,name,,sorts],n)=>{
  if(!sorts)return
  const on=choice.sort===key,b=button(name,()=>sorted(key),'sorter'+(on?' on':''))
  if(on){b.append(el('span',choice.down?' ↓':' ↑'));heads[n].ariaSort=choice.down?'descending':'ascending'}
  heads[n].replaceChildren(b)
 })
 return list
}
function listPager(page,pages,total,to){
 const step=(glyph,name,n,off)=>{const b=button(glyph,()=>to(n));b.title=b.ariaLabel=tr(name);b.disabled=off;return b}
 const jump=select(Array.from({length:pages},(_,n)=>[n+1,(n+1)+' / '+pages]),page,v=>to(Number(v)));jump.ariaLabel='Go to page';jump.disabled=pages<2
 $('paging').replaceChildren(step('«','First page',1,page<2),step('‹','Previous page',page-1,page<2),jump,step('›','Next page',page+1,page>=pages),step('»','Last page',pages,page>=pages),el('span','Total records: '+total))
}
const pageSizes=[5,250]
// The columns to show and their order, if they can be chosen. `paged` lists also ask for the size of a page.
function tableOptions({columns,choice,save,paged,fixed=fixedColumns},...more){
 const list=block('seasonlist');let held
 const movable=n=>choice.arranged[n]&&!fixed.includes(choice.arranged[n][0])
 const place=(from,to)=>{if(!movable(from)||!movable(to))return;choice.arranged.splice(to,0,...choice.arranged.splice(from,1));save();draw()}
 const draw=()=>list.replaceChildren(...choice.arranged.map(([key,on],n)=>{
  const box=el('input'),label=el('label','','columnname');box.type='checkbox';box.checked=on;box.disabled=!movable(n)
  box.onchange=()=>{choice.arranged[n][1]=box.checked;save()}
  label.append(box,el('span',columns.find(c=>c[0]===key)[1]))
  if(!movable(n))return block('dashrow',label)
  const move=(to,glyph,name)=>{const b=button(glyph,()=>place(n,to));b.title=b.ariaLabel=tr(name);b.disabled=!movable(to);return b}
  const row=block('dashrow',label,actions(move(n-1,'↑','Move up'),move(n+1,'↓','Move down')))
  row.draggable=true;row.ondragstart=e=>{held=n;e.dataTransfer.effectAllowed='move';e.dataTransfer.setData('text/plain',key)}
  row.ondragover=e=>{if(held!==undefined)e.preventDefault()};row.ondrop=e=>{e.preventDefault();const from=held;held=undefined;if(from!==undefined&&from!==n)place(from,n)};row.ondragend=()=>{held=undefined}
  return row
 }))
 if(paged){
  const size=el('input'),label=el('label','Page size');size.type='number';[size.min,size.max]=pageSizes;size.value=choice.size
  size.onchange=()=>{
   const n=Number(size.value),fits=Number.isInteger(n)&&n>=pageSizes[0]&&n<=pageSizes[1]
   note(fits?'':'Choose a page size between 5 and 250',!fits);if(fits)$('problem').textContent=''
   if(fits){choice.size=n;save()}
  }
  label.append(size);more.unshift(label,el('small','How many rows each page shows'))
 }
 if(!columns)return popup('Table options',...more)
 draw();popup('Table options',...more,el('h3','Columns'),el('p','Choose the columns to show, and drag them into the order you want.'),list,actions(button('Reset columns',()=>{choice.arranged=arrange(columns,null,fixed);save();draw()})))
}
// Fields whose choices are names of things, which are never translated.
const namedChoices=['qualityProfileId','genres','releaseGroups','certification','tags','movieFileQualities','episodeFileQualities','studio','collection','network','keywords','rootFolderPath','titles','lists']
function readNumber(text,bytes){
 const m=text.trim().match(/^(-?[\d.]+)\s*(?:([kmgt])i?b?)?$/i)
 if(!m||m[2]&&!bytes)throw Error('Enter a number for each filter that needs one')
 return Number(m[1])*(m[2]?1024**(' kmgt'.indexOf(m[2].toLowerCase())):1)
}
// One line of a custom filter. Its read() gives the term back.
function filterLine(fields,data,term,again){
 const line=block('filterline'),field=fields.find(f=>f[0]===term.key)
 if(!field){
  // From an application that knows more. It is kept as it is.
  line.append(raw(el('span',term.key)));line.read=()=>term;return line
 }
 const [key,,type,choices]=field,kinds=operators[type],what=raw(select(fields.map(f=>[f[0],tr(f[1])]).sort((a,b)=>a[1].localeCompare(b[1])),key)),how=select(kinds,kinds.some(k=>k[0]===term.type)?term.type:kinds[0][0])
 what.ariaLabel='Property';how.ariaLabel='Comparison'
 what.onchange=()=>again({key:what.value,value:[],type:''})
 const values=[term.value??[]].flat();let value
 if(type==='date'){
  const relative=/^(not)?in/i.test(how.value),old=term.value
  how.onchange=()=>again({key,type:how.value,value:/^(not)?in/i.test(how.value)===relative?read():''})
  if(relative){
   const n=el('input'),unit=select(dateUnits,old?.time||dateUnits[0]);n.type='number';n.min=0;n.required=true;n.value=old?.value??'';n.ariaLabel='Value'
   value=block('filtervalue',n,unit);value.read=()=>({time:unit.value,value:Number(n.value)})
  }else{value=el('input');value.type='date';value.required=true;value.value=typeof old==='string'?old.slice(0,10):'';value.read=()=>value.value}
 }else if(typeof choices==='function'){
  const all=choices(data).map(([v,name])=>[v,name]);for(const v of values)if(!all.some(o=>o[0]===v))all.push([v,String(v)])
  value=select(all.map((o,n)=>[n,o[1]]),'');value.multiple=true;value.required=true;value.size=Math.min(5,Math.max(2,all.length))
  if(namedChoices.includes(key))raw(value)
  ;[...value.options].forEach((o,n)=>o.selected=values.includes(all[n][0]))
  value.read=()=>[...value.selectedOptions].map(o=>all[o.value][0])
 }else{
  // Several values are possible, and one of them has to match.
  value=el('input');value.required=true;value.value=values.join('; ');if(choices==='bytes')value.placeholder='10 GB'
  value.read=()=>value.value.split(';').map(v=>v.trim()).filter(Boolean).map(v=>type==='number'?readNumber(v,choices==='bytes'):v)
 }
 if(!value.ariaLabel)value.ariaLabel='Value'
 const read=()=>({key,value:value.read(),type:how.value})
 line.read=read;line.append(what,how,value);return line
}
// `own` says which properties the filters of a list have, and how they are kept.
async function editFilter(own,old={}){
 const data=await own.data(),first=()=>({key:own.fields[0][0],value:[],type:''})
 const f=el('form','','fields'),name=el('input'),lines=block('filterlines'),named=el('label','Filter name');named.append(name);name.required=true;name.value=old.label||''
 const add=(term,at)=>{
  const line=filterLine(own.fields,data,term,next=>add(next,line))
  line.append(button('Remove',()=>{line.remove();if(!lines.children.length)add(first())}))
  at?at.replaceWith(line):lines.append(line)
 }
 for(const term of old.filters?.length?old.filters:[first()])add(term)
 f.append(named,lines,actions(button('Add rule',()=>add(first())),el('button','Save','primary')))
 f.onsubmit=e=>{e.preventDefault();run(async()=>{
  const {id}=await own.save({id:old.id||'',label:name.value.trim(),filters:JSON.stringify([...lines.children].map(l=>l.read()))})
  own.choice.filter='own-'+id;own.keep();after='';$('modal').close();await own.again();note('Filter saved')
 })}
 popup('Custom filter',f)
}
function manageFilters(own){
 const rows=own.rows.map(v=>block('dashrow',raw(el('strong',v.label)),actions(button('Edit',()=>editFilter(own,v)),button('Remove',async()=>{
  if(!sure('filter',v.label))return
  await own.remove(v.id);if(own.choice.filter==='own-'+v.id){own.choice.filter='all';own.keep()}
  await own.again();manageFilters({...own,rows:own.rows.filter(o=>o!==v)})
 }))))
 return rows.length?popup('Custom filters',block('seasonlist',...rows),actions(button('New Filter',()=>editFilter(own),'primary'))):editFilter(own)
}
// What the Filter menu lists: the usual filters, then a person's own by name.
function filterItems(rules,choice,pick,own){
 const item=r=>{const i=menuItem(r.name,choice.filter===r.key&&'✓',()=>pick(r.key));return r.own?raw(i):i},mine=rules.filter(r=>r.own).sort((a,b)=>a.name.localeCompare(b.name))
 return [...rules.filter(r=>!r.own).map(item),...mine.length?[el('hr'),...mine.map(item)]:[],...own?[el('hr'),menuItem('Custom filters',false,()=>manageFilters(own))]:[]]
}
// A button at the right of the toolbar. It opens a menu of what `fill` lists, or does something else.
function toolMenu(glyph,label,fill){
 const b=button(tr(label),()=>below.open(),'',glyph),below=menuBelow(b,fill)
 b.title=tr(label)
 let end=$('tools').querySelector('.toolsend');if(!end){end=block('toolsend'+($('tools').querySelector('.push')?'':' push'));$('tools').append(end)}
 end.append(b);$('panel').append(below.menu)
 return b
}
// The menu itself, which any button can open.
function menuBelow(b,fill){
 const menu=block('menu'),open=()=>{
  if(menu.matches(':popover-open'))return menu.hidePopover()
  const items=fill();if(!items)return
  const at=b.getBoundingClientRect();menu.replaceChildren(...items)
  menu.style.top=at.bottom+'px';menu.style.right=Math.max(0,Math.min(innerWidth-at.right,innerWidth-240))+'px'
  menu.showPopover();menu.querySelector('.on,button')?.focus()
 }
 menu.popover='manual';menu.role='menu'
 menu.onclick=e=>{if(e.target.closest('button'))menu.hidePopover()}
 menu.onkeydown=e=>{
  const all=[...menu.querySelectorAll('button')],step={ArrowDown:1,ArrowUp:-1}[e.key]
  if(e.key==='Escape'){menu.hidePopover();b.focus()}
  if(step){e.preventDefault();all[(all.indexOf(document.activeElement)+step+all.length)%all.length].focus()}
 }
 return {menu,open}
}
document.addEventListener('pointerdown',e=>{for(const menu of document.querySelectorAll('.menu:popover-open'))if(!menu.contains(e.target)&&!e.target.closest?.('#tools,#actions,#bell'))menu.hidePopover()})
function menuItem(name,mark,fn){
 const b=button(name,fn,mark?'on':'');b.role='menuitemradio';b.ariaChecked=String(!!mark)
 if(mark)b.append(el('span',mark))
 return b
}
// What the custom filters of joined lists can ask for.
const historyEvents=[['grabbed','Grabbed'],['imported','Imported'],['failed','Failed'],['deleted','Deleted'],['renamed','Renamed'],['ignored','Ignored']]
const queueStates=[['queued','Queued'],['paused','Paused'],['downloading','Downloading'],['completed','Completed'],['failed','Failed'],['warning','Warning'],['delay','Delayed'],['downloadClientUnavailable','Download client unavailable']]
const joinedFields={
 monitored:['monitored','Monitored','only',yesNo],unmonitored:['unmonitored','Include unmonitored','only',yesNo],specials:['specials','Include specials','only',yesNo],profiles:['profiles','Quality profile','only',profiled],tags:['tags','Tags','only',tagged],seriesType:['seriesType','Series type','only',()=>Object.entries(seriesTypes)],
 titles:['titles','Movie or series','only',d=>d.titles],event:['event','Event type','only',()=>historyEvents],quality:['quality','Quality','only',()=>[...qualityNames].filter(q=>q[0]>=0)],
 languages:['languages','Languages','only',d=>d.languages],protocol:['protocol','Protocol','only',()=>[['usenet','Usenet'],['torrent','Torrent']]],status:['status','Status','only',()=>queueStates]
}
// A filter as the server reads it: all values of each property.
function joinedTerms(terms){
 const out={}
 for(const {key,value} of terms)out[key]=[...new Set([...out[key]||[],...[value].flat()])]
 return out
}
// The usual filters of a list and the person's own, and what their windows need.
async function listFilters({list,filters,fields,choice,usual,keep,again}){
 const known=await api('list-options',{list}),rules=[...filters.map(([key,name,terms])=>({key,name,terms})),...known.filters.map(f=>({key:'own-'+f.id,name:f.label,terms:joinedTerms(f.filters),own:true}))]
 if(!rules.some(r=>r.key===choice.filter))choice.filter=usual
 const own=fields.length&&{
  fields:fields.map(k=>joinedFields[k]),rows:known.filters,choice,
  data:async()=>({...known,tags:fields.includes('tags')?await api('call',{kind:'movie',method:'GET',path:'tag'}):[],titles:fields.includes('titles')?(await api('library-titles')).map(x=>[x.kind+':'+x.id,x.title]).sort((a,b)=>a[1].localeCompare(b[1])):[]}),
  save:f=>api('save-library-filter',{kind:list,...f}),remove:id=>api('delete-library-filter',{kind:list,id}),keep,again
 }
 return {rules,own}
}
// A list that films and series share. The server joins, filters, sorts and pages it.
async function joinedList(gen,spec){
 const {list,cells,fixed=['status','actions']}=spec
 // An address can ask for one type.
 if(asked){keepLast('list-'+list,{kind:asked});asked=''}
 const last=lastChoices('list-'+list).kind,kind=['movie','series'].includes(last)?last:''
 const columns=spec.columns[kind],fields=typeof spec.fields==='function'?spec.fields(kind):spec.fields||[],usual={sort:'title',down:false,size:20,filter:'all',...spec.usual[''],...spec.usual[kind]},store='list-'+list+(kind&&'-'+kind)
 let saved;try{saved=JSON.parse(localStorage[store])}catch{}
 const choice={...usual,...saved,arranged:arrange(columns,saved?.arranged,fixed)},keep=()=>{localStorage[store]=JSON.stringify(choice)}
 if(choice.sort!==usual.sort&&!columns.some(c=>c[0]===choice.sort&&c[3]))Object.assign(choice,{sort:usual.sort,down:usual.down})
 const again=()=>{for(const k of ['tools','panel','results','paging'])$(k).replaceChildren();return joinedList(gen,spec)}
 const {rules,own}=await listFilters({list,filters:spec.filters,fields,choice,usual:usual.filter,keep,again});if(gen!==seq)return
 const picks=makePicks(new Set(),x=>x.kind+':'+x.id),tabs=block('tabs');let rows=[],turn=0
 for(const [value,label] of [['','All'],['movie','Movies'],['series','Series']])tabs.append(button(label,()=>{keepLast('list-'+list,{kind:value});after='';return again()},kind===value?'selected':''))
 const fresh=()=>{after='';keep();return load()}
 const terms=()=>rules.find(r=>r.key===choice.filter).terms
 const me={list,kind,choice,load,terms,total:0,chosen:()=>rows.filter(picks.has),act}
 async function act(action,options={},items=me.chosen()){
  const done=await api('act',{action,items:JSON.stringify(items.map(({kind,id})=>({kind,id}))),...options})
  await load();note(done.problem,!!done.problem);return done
 }
 // Reading again because something changed leaves the ticks of the rows that are still there.
 async function load(again){
  const mine=++turn,got=await api('joined',{list,kind,sort:choice.sort,down:choice.down?1:0,size:choice.size,page:after||1,filters:JSON.stringify(terms())})
  const beside=await spec.beside?.(got.records)
  if(gen!==seq||mine!==turn)return
  me.beside=beside;me.total=got.totalRecords;rows=got.records;after=String(got.page)
  const kept=again===true?rows.filter(picks.has):[];picks.ids.clear();picks.all(kept,true)
  $('results').replaceChildren();$('paging').replaceChildren();filterTool.classList.toggle('on',choice.filter!==usual.filter)
  if(!rows.length){picks.changed();return choice.filter===usual.filter?empty(...spec.nothing):empty('Nothing matches this filter','Choose another filter to see more.')}
  listTable({columns,choice,cells,rows,picks:spec.selects===false?undefined:picks,context:me,titled:'title',sorted:key=>{sortBy(choice,key);return fresh()}})
  // A click on a row, beside its links and buttons and not to select text, opens it.
  if(spec.opens)$('results').querySelectorAll('tbody tr').forEach((line,n)=>{const x=rows[n];line.classList.add('opens');line.onclick=e=>{if(!e.target.closest('a,button,input,label,.details')&&!String(window.getSelection?.()||''))run(()=>spec.opens(x))}})
  listPager(got.page,Math.max(1,Math.ceil(got.totalRecords/got.pageSize)),got.totalRecords,n=>{after=String(n);scrollTo(0,0);return load()})
 }
 $('panel').append(block('homeheading',el('h1',page),tabs))
 const buttons=(spec.tools||[]).map(([glyph,label,fn,fits=()=>true])=>{const named=typeof label==='function';tool(glyph,named?label(me):label,()=>fn(me));return [$('tools').lastElementChild,fits,named&&label]})
 // Each needs a ticked row that it fits, any row in the list, or nothing. A button that ends its work is enabled again, so this comes after it.
 const mark=()=>{const some=me.chosen();for(const [b,fits,label] of buttons){b.disabled=fits==='rows'?!rows.length:fits!=='always'&&!some.some(fits);if(label)b.title=b.lastChild.textContent=tr(label(me))}}
 picks.changed=()=>{mark();queueMicrotask(()=>setTimeout(mark))}
 toolMenu('View','Options',()=>{tableOptions({columns,choice,fixed,paged:true,save:()=>{keep();run(fresh)}})})
 const filterTool=toolMenu('Filter','Filter',()=>filterItems(rules,choice,key=>{choice.filter=key;return fresh()},own))
 await load();if(gen===seq)redraw=()=>load(true)
}
