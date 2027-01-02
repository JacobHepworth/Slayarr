// The calendar: films on their release days and episodes on the day they air, for both types together.
const calendarViews=[['month','Month'],['week','Week'],['forecast','Forecast'],['day','Day'],['agenda','Agenda']]
// What the calendar can show, for which type, whether it does at first, and what it is.
const calendarShows=[
 ['showMovieInformation','movie',true,'Show movie information','Genres, kind of release and certification'],
 ['showCinemaRelease','movie',true,'Show cinema releases','The day a movie opens in cinemas'],
 ['showDigitalRelease','movie',true,'Show digital releases','The day a movie can be streamed or bought online'],
 ['showPhysicalRelease','movie',true,'Show physical releases','The day a movie comes out on disc'],
 ['collapseMultipleEpisodes','series',false,'Collapse multiple episodes','Episodes of one season on the same day share an entry'],
 ['showCoverArt','series',true,'Show cover art','Posters of series in the agenda'],
 ['showEpisodeInformation','series',true,'Show episode information','Title and number of each episode'],
 ['showFinaleIcon','series',false,'Icon for finales','Marks the last episode of a season or series'],
 ['showSpecialIcon','series',false,'Icon for specials','Marks episodes of season 0'],
 ['showCutoffUnmetIcon','',false,'Icon for cutoff unmet','Marks files that can still be upgraded'],
 ['fullColorEvents','',false,'Full color entries','Colors the whole entry instead of its edge']]
let calendarTime=new Date()
// The day that is marked moves on at midnight, also on a page that stays open.
let dayTimer
function markToday(){const today=isoDay(inZone(new Date()));for(const day of $('results').querySelectorAll('.calendarday'))day.classList.toggle('today',day.dataset.day===today)}
function untilTomorrow(){const now=inZone(new Date());return new Date(now.getFullYear(),now.getMonth(),now.getDate()+1)-now}
const isoDay=d=>[d.getFullYear(),String(d.getMonth()+1).padStart(2,'0'),String(d.getDate()).padStart(2,'0')].join('-')
const dayAfter=(d,n)=>new Date(d.getFullYear(),d.getMonth(),d.getDate()+n)
// The days that a view shows around this one.
function calendarDays(view,time,first,count){
 const weekStart=d=>dayAfter(d,-((d.getDay()-first+7)%7)),month=n=>new Date(time.getFullYear(),time.getMonth()+n,1)
 const [from,to]={
  day:()=>[time,time],week:()=>[weekStart(time),dayAfter(weekStart(time),6)],forecast:()=>[dayAfter(time,-1),dayAfter(time,count-2)],
  month:()=>[weekStart(month(0)),dayAfter(weekStart(dayAfter(month(1),-1)),6)],
  agenda:()=>[dayAfter(time,-1),new Date(time.getFullYear(),time.getMonth()+1,Math.min(time.getDate(),new Date(time.getFullYear(),time.getMonth()+2,0).getDate()))]
 }[view]()
 const days=[];for(let d=dayAfter(from,0);isoDay(d)<=isoDay(to);d=dayAfter(d,1))days.push(d)
 return days
}
// The same view, one step back or forward. The last days of a long month stay in the next one.
function calendarStep(view,time,by,count){
 if(view==='month'){const y=time.getFullYear(),m=time.getMonth()+by;return new Date(y,m,Math.min(time.getDate(),new Date(y,m+1,0).getDate()))}
 return dayAfter(time,by*({week:7,forecast:count}[view]||1))
}
function calendarTitle(view,time,days){
 if(view==='day')return formatDate(time,prefs.look.longDateFormat)
 if(view==='month')return formatDate(time,'MMMM YYYY')
 if(view==='agenda')return tr('Agenda')
 const a=days[0],b=days.at(-1),year=a.getFullYear()===b.getFullYear(),same=year&&a.getMonth()===b.getMonth()
 return formatDate(a,year?'MMM D':'MMM D YYYY')+' — '+formatDate(b,same?'D YYYY':'MMM D YYYY')
}
// What the colour of an entry says, by type.
const calendarStates={
 downloaded:{movie:['Downloaded','The movie is there and monitored'],series:['Downloaded','The episode is there']},
 downloading:{movie:['Queued','The movie is in the queue'],series:['Downloading','The episode is in the queue']},
 missing:{movie:['Missing','The movie is monitored, available and not there'],series:['Missing','The episode has aired and is not there']},
 missingUnmonitored:{movie:['Missing, unmonitored','The movie is neither monitored nor there']},
 unaired:{movie:['Unreleased','The movie is not available yet'],series:['Unaired','The episode has not aired yet']},
 onAir:{series:['On Air','The episode is airing now']},
 unmonitored:{movie:['Downloaded, unmonitored','The movie is there and not monitored'],series:['Unmonitored','The episode is not monitored']}
}
function filmDay(x,loading){return loading?'downloading':x.hasFile?x.monitored?'downloaded':'unmonitored':!x.monitored?'missingUnmonitored':x.isAvailable?'missing':'unaired'}
function episodeDay(all,loading,now=Date.now()){
 if(all.every(x=>x.hasFile))return 'downloaded'
 if(loading)return 'downloading'
 if(!all.some(x=>x.monitored&&x.series.monitored))return 'unmonitored'
 const from=Date.parse(all[0].airDateUtc),to=Date.parse(all.at(-1).airDateUtc)+(all[0].series.runtime||0)*60000
 return now>from&&now<to?'onAir':to<now?'missing':'unaired'
}
// Films on each of their release days that show, then episodes, which can share an entry.
function calendarEntries(films,episodes,shows){
 const out=[]
 for(const x of films){
  const days=new Map()
  for(const [key,on,name] of [['inCinemas','showCinemaRelease','Cinema'],['digitalRelease','showDigitalRelease','Digital'],['physicalRelease','showPhysicalRelease','Physical']]){
   if(shows[on]&&x[key]){const d=x[key].slice(0,10);days.set(d,[...days.get(d)||[],name])}
  }
  for(const [day,types] of days)out.push({kind:'movie',day,all:[x],types,name:x.title})
 }
 const groups=new Map()
 for(const x of episodes){const key=shows.collapseMultipleEpisodes?[x.airDate,x.seriesId,x.seasonNumber].join():x.id;groups.set(key,[...groups.get(key)||[],x])}
 for(const all of groups.values()){all.sort((a,b)=>a.episodeNumber-b.episodeNumber);out.push({kind:'series',day:all[0].airDate,all,name:all[0].series.title})}
 return out.sort((a,b)=>a.day<b.day?-1:a.day>b.day?1:a.name.localeCompare(b.name))
}
const calendarMark=(glyph,name,tone='')=>{const n=el('span','','mark '+tone);n.append(icon(glyph));n.title=n.ariaLabel=name;n.role='img';return n}
function calendarMarks({kind,all},loads,shows){
 const x=all[0],last=all.at(-1),out=[],add=(...mark)=>out.push(calendarMark(...mark))
 if(kind==='series'&&x.series.seriesType==='anime'&&x.seasonNumber>0&&all.some(e=>!e.absoluteEpisodeNumber))add('Warn','The episode has no absolute number','warned')
 else if(x.unverifiedSceneNumbering)add('Warn','The scene number is not verified yet','warned')
 if(loads[0]){const {glyph,tone,name}=queueState(loads[0]);add(glyph,name,tone)}
 if(shows.showCutoffUnmetIcon&&all.some(e=>(e.movieFile||e.episodeFile)?.qualityCutoffNotMet))add('Cutoff','The cutoff has not been met','warned')
 if(kind==='series'){
  if(x.episodeNumber===1&&x.seasonNumber>0)add('Premiere',x.seasonNumber===1?'Series premiere':'Season premiere','waits')
  if(shows.showFinaleIcon&&last.finaleType)add('Finale',last.finaleType==='series'?'Series finale':'Season finale',last.finaleType==='series'?'failed':'warned')
  if(shows.showSpecialIcon&&(x.seasonNumber===0||x.episodeNumber===0))add('Special','Special')
 }
 return out
}
function calendarEntry(entry,loading,shows,agenda=false){
 const {kind,all}=entry,x=all[0],tv=kind==='series',loads=all.map(e=>loading.get(kind+':'+e.id)).filter(Boolean),state=tv?episodeDay(all,loads.length):filmDay(x,loads.length)
 const many=all.length>1,box=many?el('summary'):tv?link('',()=>episodeWindow(x.id)):titleLink({kind:'movie',id:x.id,title:''})
 box.className='event is-'+state
 const text=block('eventtext',block('eventhead',raw(el('strong',entry.name)),block('marks',...calendarMarks(entry,loads,shows))))
 if(tv&&shows.showEpisodeInformation)text.append(many?el('span',episodeNumber(x,x.series)+' - '+episodeNumber(all.at(-1),x.series)):raw(el('span',(x.title||'TBA')+' • '+episodeNumber(x,x.series))))
 if(!tv&&shows.showMovieInformation){if(x.genres?.length)text.append(raw(el('span',x.genres.slice(0,2).join(', '))));text.append(el('span',[...entry.types,x.certification].filter(Boolean).join(' • ')))}
 if(agenda&&tv&&shows.showCoverArt){const cover=x.series.images?.find(i=>i.coverType==='poster')?.remoteUrl;box.append(poster({kind,poster:cover?'/'+cover.split('/').pop():''}))}
 box.append(text);box.title=[entry.name,tv?all.map(e=>episodeNumber(e,x.series)).join(', '):entry.types.join(', '),calendarStates[state][kind][1]].join(' • ')
 if(!many)return box
 const fold=el('details','','eventgroup');fold.append(box,...all.map(e=>calendarEntry({...entry,all:[e]},loading,shows,agenda)));return fold
}
function calendarLegend(kind,shows){
 const line=block('legend'),types=kind?[kind]:['movie','series']
 for(const [state,names] of Object.entries(calendarStates)){
  const own=types.map(t=>names[t]).filter(Boolean);if(!own.length)continue
  const n=el('span',[...new Set(own.map(o=>o[0]))].join(' / '),'event is-'+state);n.title=own.map(o=>o[1]).join('. ');line.append(n)
 }
 const marks=[...kind!=='movie'?[['Premiere','Premiere','waits'],...shows.showFinaleIcon?[['Finale','Season finale','warned'],['Finale','Series finale','failed']]:[],...shows.showSpecialIcon?[['Special','Special']]:[]]:[],...shows.showCutoffUnmetIcon?[['Cutoff','Cutoff not met','warned']]:[]]
 for(const [glyph,name,tone] of marks)line.append(block('marks',calendarMark(glyph,name,tone),el('span',name)))
 return line
}
const weekHeaders=['ddd M/D','ddd MM/DD','ddd D/M','ddd DD/MM']
function calendarOptions(kind,shows,saved){
 const yesNo=[[1,'Yes'],[0,'No']],own=calendarShows.filter(o=>!kind||!o[1]||o[1]===kind),part=(type,name)=>{const rows=own.filter(o=>o[1]===type);return rows.length?[name,...rows.map(([key,,,label,help])=>[key,label,Number(shows[key]),yesNo,true,{help}])]:[]}
 const days=Array.from({length:7},(_,n)=>[n,new Intl.DateTimeFormat(prefs.locale,{weekday:'long'}).format(new Date(2024,0,7+n))])
 popup('Calendar options',asking(form([...part('movie','Movies'),...part('series','Series'),...part('','Movies and series'),'Everywhere in Slayarr',
  ['firstDayOfWeek','First day of week',prefs.ui.firstDayOfWeek,days],['calendarWeekColumnHeader','Week column header',prefs.look.calendarWeekColumnHeader,weekHeaders.map(f=>[f,formatDate(new Date(),f)]),true,{help:'Above each day in the week and the forecast'}],
  ['timeFormat','Time',prefs.look.timeFormat,[...new Set(['h(:mm)a','HH:mm',prefs.look.timeFormat])].map(f=>[f,formatDate(new Date(2024,0,1,17,30),f)])],
  ['enableColorImpairedMode','High contrast status labels',Number(prefs.ui.enableColorImpairedMode),yesNo]],'Save',async d=>{
   keepLast('calendar',{shows:{...shows,...Object.fromEntries(own.map(o=>[o[0],d[o[0]]==='1']))}})
   await storePreferences('look',{calendarWeekColumnHeader:d.calendarWeekColumnHeader,timeFormat:d.timeFormat})
   await storePreferences('ui',{firstDayOfWeek:Number(d.firstDayOfWeek),enableColorImpairedMode:d.enableColorImpairedMode==='1'})
   $('modal').close();return saved()
  })))
}
// The addresses for other calendars. The key is known to the server only, so the person fills it in.
async function calendarFeeds(kind,entries){
 const tags=(await api('call',{kind:'movie',method:'GET',path:'tag'})).map(t=>[t.id,t.label]),yesNo=[[0,'No'],[1,'Yes']]
 const feed=(name,path,fields)=>{
  const f=form(fields,'',()=>{}),line=el('input'),open=el('a','Subscribe','button'),label=el('label','Address');line.readOnly=true;line.name='address';line.onfocus=()=>line.select()
  const tell=()=>{
   const d=f.read(),query=new URLSearchParams()
   for(const key of ['unmonitored','premieresOnly'])if(d[key]==='1')query.set(key,'true')
   for(const type of (d.releaseTypes||'').split(',').filter(Boolean))query.append('releaseTypes',type)
   if(d.tags)query.set('tags',d.tags)
   query.set('apikey','YOUR_API_KEY')
   const address=location.host+BASE+path+'?'+query;line.value=location.protocol+'//'+address;open.href='webcal://'+address
  }
  f.addEventListener('input',tell);f.addEventListener('change',tell);label.append(line);tell()
  f.append(label,actions(button('Copy',async()=>{line.select();if(navigator.clipboard)await navigator.clipboard.writeText(line.value);else document.execCommand('copy');note('Address copied')}),open))
  return [el('h3',name),f]
 }
 const only=[['tags','Tags',[],{many:tags},false,{help:'Only titles with one of these tags'}]]
 popup('Calendar feed',el('p','Add an address to a calendar application, with Slayarr’s API key in place of YOUR_API_KEY. The page does not know the key. Events last the whole day.'),
  ...kind!=='series'?feed('Movies','/radarr/feed/v3/calendar/Radarr.ics',[['unmonitored','Include unmonitored',0,yesNo],['releaseTypes','Kinds of release',[],{many:[['cinemaRelease','Cinema'],['digitalRelease','Digital'],['physicalRelease','Physical']]},false,{help:'None means all'}],...only]):[],
  ...kind!=='movie'?feed('Series','/sonarr/feed/v5/calendar/Sonarr.ics',[['unmonitored','Include unmonitored',0,yesNo],['premieresOnly','Season premieres only',0,yesNo],...only]):[],
  el('h3','File'),el('p','What the calendar shows now, as a file without a subscription.'),actions(button('Export .ics',()=>exportCalendar(entries()))))
}
function exportCalendar(entries){
 const esc=s=>s.replace(/\\/g,'\\\\').replace(/\r?\n/g,'\\n').replace(/[,;]/g,s=>'\\'+s),now=new Date().toISOString().replace(/[-:]/g,'').split('.')[0]+'Z'
 const lines=['BEGIN:VCALENDAR','VERSION:2.0','PRODID:-//Slayarr//Calendar//EN']
 for(const {kind,day,all,types} of entries)for(const x of all){
  const title=kind==='movie'?x.title+' ('+types.join(', ')+')':episodeName(x,x.series)
  lines.push('BEGIN:VEVENT','UID:'+encodeURIComponent(kind+'-'+x.id+'-'+day)+'@slayarr.local','DTSTAMP:'+now,'DTSTART;VALUE=DATE:'+day.replaceAll('-',''),'SUMMARY:'+esc(title),'END:VEVENT')
 }
 lines.push('END:VCALENDAR','')
 const a=el('a');a.href=URL.createObjectURL(new Blob([lines.join('\r\n')],{type:'text/calendar'}));a.download='Slayarr-'+isoDay(calendarTime)+'.ics';a.click();setTimeout(()=>URL.revokeObjectURL(a.href),1000)
}
async function calendar(gen){
 if(asked){keepLast('calendar',{kind:asked});asked=''}
 const last=lastChoices('calendar'),kind=['movie','series'].includes(last.kind)?last.kind:'',small=innerWidth<=768
 const views=calendarViews.filter(v=>!small||v[0]!=='month'),view=views.some(v=>v[0]===last.view)?last.view:small?'day':'month'
 const shows={...Object.fromEntries(calendarShows.map(o=>[o[0],o[2]])),...last.shows},again=()=>render(),keep=v=>{keepLast('calendar',v);return again()}
 const choice={filter:last.filter||'monitored'},fields=['unmonitored',...kind!=='movie'?['specials']:[],'tags']
 const {rules,own}=await listFilters({list:'calendar',filters:[['all','All',{unmonitored:true}],['monitored','Monitored Only',{unmonitored:false}]],fields,choice,usual:'monitored',keep:()=>keepLast('calendar',{filter:choice.filter}),again});if(gen!==seq)return
 const count=Math.max(3,Math.min(7,Math.floor(($('panel').clientWidth||innerWidth)/150))),days=calendarDays(view,calendarTime,prefs.ui.firstDayOfWeek,count),start=isoDay(days[0]),end=isoDay(days.at(-1))
 let entries=[],missing=[]
 const tabs=block('tabs');for(const [value,label] of [['','All'],['movie','Movies'],['series','Series']])tabs.append(button(label,()=>keep({kind:value}),kind===value?'selected':''))
 tool('Calendar','iCal Link',()=>calendarFeeds(kind,()=>entries))
 tool('Refresh','RSS Sync',async()=>{await api('call',{kind:'movie',method:'POST',path:'command',body:JSON.stringify({name:'RssSync'})});note('RSS Sync started')})
 tool('Search','Search for Missing',async()=>{const done=await api('act',{action:'wanted-search',items:JSON.stringify(missing)});note(done.problem||'Search started',!!done.problem)})
 const search=$('tools').lastElementChild,mark=()=>{search.disabled=!missing.length}
 toolMenu('View','Options',()=>{calendarOptions(kind,shows,again)})
 toolMenu('Filter','Filter',()=>filterItems(rules,choice,key=>keep({filter:key}),own)).classList.toggle('on',choice.filter!=='monitored')
 const move=(glyph,name,to)=>{const b=button(glyph,()=>{calendarTime=to();return again()});b.title=b.ariaLabel=name;b.disabled=view==='agenda';return b},date=el('input')
 date.type='date';date.value=isoDay(calendarTime);date.ariaLabel=date.title='Go to date';date.disabled=view==='agenda'
 date.onchange=()=>{const [y,m,d]=date.value.split('-').map(Number);if(!d)return;const to=new Date(y,m-1,d);calendarTime=view==='forecast'?dayAfter(to,1-(to.getDay()-days[0].getDay()+7)%7):to;return run(again)}
 const which=block('tabs',...views.map(([key,name])=>button(name,()=>keep({view:key}),key===view?'selected':'')))
 $('panel').append(block('homeheading',el('h1','Calendar'),tabs),block('calendarbar',actions(move('‹','Previous',()=>calendarStep(view,calendarTime,-1,count)),move('›','Next',()=>calendarStep(view,calendarTime,1,count)),move('Today','Today',()=>inZone(new Date())),date),raw(el('h2',calendarTitle(view,calendarTime,days))),which))
 async function load(){
  const terms=rules.find(r=>r.key===choice.filter).terms,one=(key,none)=>[terms[key]??none].flat().includes(true),tags=terms.tags?.length?{tags:terms.tags.join()}:{}
  const ask=(type,query)=>kind&&kind!==type?[]:api('call',{kind:type,method:'GET',path:'calendar',query:String(new URLSearchParams({start,end,...tags,...query}))})
  const [films,episodes]=await Promise.all([ask('movie',{unmonitored:one('unmonitored',true)}),ask('series',{includeUnmonitored:one('unmonitored',true),includeSpecials:one('specials',true),includeSeries:true,includeEpisodeFile:true})])
  const rows=[...films.map(x=>({kind:'movie',id:x.id})),...episodes.map(x=>({kind:'series',id:x.id}))],loading=await downloadsOf(rows)
  if(gen!==seq)return
  entries=calendarEntries(films,episodes,shows).filter(e=>e.day>=start&&e.day<=end)
  // As upstream, films count from their cinema release and episodes from the day they air.
  const due=x=>x&&x.slice(0,10)>=start&&x.slice(0,10)<=end&&Date.parse(x)<Date.now()
  missing=[...films.filter(x=>!x.hasFile&&due(x.inCinemas)).map(x=>({kind:'movie',id:x.id})),...episodes.filter(x=>!x.hasFile&&due(x.airDateUtc)).map(x=>({kind:'series',id:x.id}))].filter(x=>!loading.has(x.kind+':'+x.id))
  mark();const of=d=>entries.filter(e=>e.day===d).map(e=>calendarEntry(e,loading,shows,view==='agenda')),box=block('calendar'+(shows.fullColorEvents?' fullcolor':''))
  if(view==='agenda'){
   if(!entries.length)box.append(el('p','Nothing in the next month'))
   for(const d of days){const all=of(isoDay(d));if(all.length)box.append(block('agendaday',raw(el('h3',formatDate(d,prefs.look.longDateFormat))),block('agendalist',...all)))}
  }else{
   const grid=block('week '+view);grid.style.gridTemplateColumns='repeat('+(view==='month'?7:days.length)+',minmax(0,1fr))'
   if(view!=='day')for(const d of days.slice(0,7))grid.append(raw(el('div',formatDate(d,view==='month'?'ddd':prefs.look.calendarWeekColumnHeader),'day')))
   for(const d of days){
    const key=isoDay(d),cell=block('calendarday'+(view==='month'&&d.getMonth()!==calendarTime.getMonth()?' other':''),...view==='month'?[el('span',d.getDate(),'number')]:[],...of(key))
    cell.dataset.day=key;grid.append(cell)
   }
   box.append(block('scroll',grid))
  }
  $('results').replaceChildren(box,calendarLegend(kind,shows));markToday()
 }
 const wait=()=>{clearTimeout(dayTimer);dayTimer=setTimeout(()=>{if(gen===seq){markToday();wait()}},untilTomorrow()+1000)}
 await load();if(gen===seq){redraw=load;wait()}
}
