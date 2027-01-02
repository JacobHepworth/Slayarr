// Statistics of the series in the library, as Sonarr draws them. Radarr has none for films.
const statisticsFields=[['rootFolderPath','Root folder path','exact',d=>d.folders],['monitored','Monitored','exact',yesNo],['qualityProfileId','Quality profile','exact',profiled],['seriesType','Series type','exact',()=>pairs(seriesTypes)],['tags','Tags','array',tagged]]
const statisticsKeys={rootFolderPath:'rootFolderPaths',qualityProfileId:'qualityProfileIds',seriesType:'seriesTypes',tags:'tagIds'}
// A filter as Sonarr's API asks for it. A later line about the same property replaces an earlier one, as upstream does.
function statisticsQuery(terms){
 const out=new URLSearchParams()
 for(const {key,type,value} of terms){
  const values=[value??[]].flat(),not=['notEqual','notContains'].includes(type),name=statisticsKeys[key]
  if(key==='monitored'&&values.length===1)out.set(key,String(!!values[0]!==not))
  if(!name||!values.length)continue
  out.delete(name);out.delete(name+'Not');for(const v of values)out.append(name,v)
  if(not)out.set(name+'Not','true')
 }
 return out
}
const plainNumber=n=>(n||0).toLocaleString(prefs.locale||'en')
function shareOf(part,whole){const n=whole?Math.round(part/whole*1000)/10:0;return n===0&&part>0?'<0.1%':n+'%'}
const drawing=(tag,attributes,...inside)=>{const n=document.createElementNS('http://www.w3.org/2000/svg',tag);for(const [k,v] of Object.entries(attributes))n.setAttribute(k,v);n.append(...inside);return n}
// The part of a ring between two shares of it, from the top on.
function ringPart(from,to){
 const at=(r,share)=>{const turn=2*Math.PI*(share-.25);return (60+r*Math.cos(turn)).toFixed(2)+' '+(60+r*Math.sin(turn)).toFixed(2)}
 const end=Math.min(to,from+.9999),long=end-from>.5?1:0
 return 'M'+at(56,from)+'A56 56 0 '+long+' 1 '+at(56,end)+'L'+at(34,end)+'A34 34 0 '+long+' 0 '+at(34,from)+'Z'
}
const chartLabel=(title,items)=>title+': '+items.map(i=>i.label+' '+plainNumber(i.value)).join(', ')
// What a person left out of the charts.
const leftOut=new Set()
// The themes for colour blindness have the stripes too.
const striped=()=>prefs.ui.enableColorImpairedMode||prefs.colorBlind
// A ring and its legend, which has every number, so that nothing depends on the colours. For people who can't tell them
// apart, the parts have stripes as well.
function ringChart(title,items){
 const box=block('chart',el('h2',title)),body=block('ringchart');box.append(body)
 const draw=()=>{
  const shown=items.filter(i=>!leftOut.has(title+i.label)),whole=shown.reduce((sum,i)=>sum+i.value,0),parts=shown.filter(i=>i.value)
  const picture=drawing('svg',{viewBox:'0 0 120 120',role:'img','aria-label':chartLabel(title,items)});let from=0
  if(!parts.length)picture.append(drawing('path',{d:ringPart(0,1),class:'emptyring'}))
  for(const item of parts){
   const d=ringPart(from,from+item.value/whole),n=items.indexOf(item);from+=item.value/whole
   picture.append(drawing('path',{d,class:'slice '+item.color+(parts.length>1?'':' alone')},drawing('title',{},tr(item.label)+' '+plainNumber(item.value)+' ('+shareOf(item.value,whole)+')')))
   if(striped()&&n)picture.append(drawing('path',{d,class:'texture',fill:'url(#texture'+n+')'}))
  }
  if(striped())picture.prepend(drawing('defs',{},...items.slice(1).map((_,n)=>drawing('pattern',{id:'texture'+(n+1),width:7,height:7,patternUnits:'userSpaceOnUse',patternTransform:'rotate('+[45,135,0][n%3]+')'},drawing('rect',{width:2.5,height:7})))))
  const legend=block('legend',...items.map((item,n)=>{
   const off=leftOut.has(title+item.label),b=button('',()=>{off?leftOut.delete(title+item.label):leftOut.add(title+item.label);draw()},'key'+(off?' off':''))
   b.append(el('span','','swatch '+item.color+' stripes'+n),el('span',item.label),el('strong',plainNumber(item.value)));if(!off)b.append(raw(el('span','('+shareOf(item.value,whole)+')')))
   b.ariaPressed=String(!off);b.title=tr(off?'Show this part':'Leave this part out');return b
  }))
  body.replaceChildren(picture,legend)
 }
 draw();return box
}
// One bar for each name, with its number beside it and what else is known about it below.
function barChart(title,items){
 const most=Math.max(1,...items.map(i=>i.value)),list=el('ul','','bars')
 list.append(...items.map(i=>{
  const line=el('li'),track=block('bartrack'),fill=el('span');fill.style.width=100*i.value/most+'%';track.append(fill)
  line.append(raw(el('span',i.label,'barname')),track,raw(el('strong',plainNumber(i.value))),el('small',i.more.join(' • ')));return line
 }))
 return block('chart',el('h2',title),items.length?list:el('p','Nothing to show yet.'))
}
async function statisticsPage(gen){
 const store='statistics',choice={filter:'all'};try{Object.assign(choice,JSON.parse(localStorage[store]))}catch{/* nothing was chosen yet */}
 const known=await api('list-options',{list:'statistics'}),rules=[{key:'all',name:'All',terms:[]},...known.filters.map(f=>({key:'own-'+f.id,name:f.label,terms:f.filters,own:true}))]
 if(!rules.some(r=>r.key===choice.filter))choice.filter='all'
 const d=await callApp('series','GET','statistics',{query:statisticsQuery(rules.find(r=>r.key===choice.filter).terms)});if(gen!==seq)return
 const keep=()=>{localStorage[store]=JSON.stringify(choice)},own={
  fields:statisticsFields,rows:known.filters,choice,keep,again:()=>render(),save:f=>api('save-library-filter',{kind:'statistics',...f}),remove:id=>api('delete-library-filter',{kind:'statistics',id}),
  data:async()=>{const [tags,folders]=await Promise.all(['tag','rootfolder'].map(path=>callApp('series','GET',path)));return {tags,folders:folders.map(f=>[f.path,f.path])}}
 }
 tool('Refresh','Refresh',render)
 const filtering=toolMenu('Filter','Filter',()=>filterItems(rules,choice,key=>{choice.filter=key;keep();return render()},own));filtering.classList.toggle('on',choice.filter!=='all')
 const have=d.downloadedEpisodeCount,gone=d.missingEpisodeCount,sum=(value,label,...more)=>block('sum',raw(el('strong',value)),el('span',label),el('small',more.map(([v,name])=>v+' '+tr(name)).join(' • ')))
 const files=x=>[tr('Episode files')+': '+plainNumber(x.episodeFileCount),tr('Size on disk')+': '+size(x.sizeOnDisk)]
 $('panel').append(el('h1','Statistics'),el('p','These numbers are about the series in your library.'),block('sums',
  sum(plainNumber(d.seriesCount),'Series',[plainNumber(d.monitoredSeriesCount),'Monitored'],[plainNumber(d.completedSeriesCount),'Completed']),
  sum(plainNumber(d.seasonCount),'Seasons',[plainNumber(d.completedSeasonCount),'Completed']),
  sum(plainNumber(d.totalEpisodeCount),'Total Episodes',[plainNumber(d.monitoredEpisodeCount),'Monitored']),
  sum(plainNumber(d.episodeFileCount),'Episode Files',[shareOf(have,d.totalEpisodeCount),'Downloaded']),
  sum(plainNumber(gone),'Missing Episodes',[shareOf(have,have+gone),'Completed']),
  sum(size(d.sizeOnDisk),'Size on Disk',[size(d.episodeFileCount?d.sizeOnDisk/d.episodeFileCount:0),'Average Size per Episode'])
 ),block('charts',
  ringChart('Series by Status',[{label:'Continuing',value:d.continuingSeriesCount,color:'green'},{label:'Ended',value:d.endedSeriesCount,color:'blue'},{label:'Upcoming',value:d.upcomingSeriesCount,color:'yellow'},{label:'Deleted',value:d.deletedSeriesCount,color:'red'}]),
  ringChart('Series Type',[{label:'Standard',value:d.standardSeriesCount,color:'blue'},{label:'Daily',value:d.dailySeriesCount,color:'yellow'},{label:'Anime',value:d.animeSeriesCount,color:'violet'}]),
  ringChart('Episodes',[{label:'Downloaded',value:have,color:'green'},{label:'Missing',value:gone,color:'red'},{label:'Unaired',value:d.unairedEpisodeCount,color:'blue'},{label:'Unmonitored',value:Math.max(0,d.totalEpisodeCount-have-gone-d.unairedEpisodeCount),color:'gray'}]),
  barChart('Quality Profiles',d.qualityProfileStatistics.map(x=>({label:x.name,value:x.seriesCount,more:files(x)}))),
  barChart('Episode Qualities',d.qualityStatistics.map(x=>({label:x.quality.name,value:x.episodeFileCount,more:files(x).slice(1)}))),
  ...d.tagStatistics.length?[barChart('Series Tags',d.tagStatistics.map(x=>({label:x.label,value:x.seriesCount,more:files(x)})))]:[]
 ))
}
