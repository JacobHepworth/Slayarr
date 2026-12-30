// What an app, a client or a task changes appears without reloading. The server says which things changed, over a
// connection that needs no more than the page's own sign-in, and the page in front reads them again.
const filmNews=['movie','moviefile','moviestate'],seriesNews=['series','episodefile','episodestate'],titleNews=[...filmNews,...seriesNews,'tag','collection']
const follows={
 Dashboard:[...titleNews,'queue','health','task','indexer'],Library:[...titleNews,'naming'],Movie:[...filmNews,'tag','queue'],Show:[...seriesNews,'tag','queue'],Collections:[...filmNews,'collection'],
 Discover:['movie','importlist'],'Add Movie':['movie'],'Add Series':['series'],Episodes:titleNews,'Recycle Bin':['moviefile','episodefile'],'Unlisted Files':titleNews,Calendar:[...titleNews,'queue'],
 Statistics:[...seriesNews,'tag'],Queue:['queue'],History:['queue',...titleNews],Blocklist:['queue'],Wanted:[...titleNews,'queue'],Missing:[...titleNews,'queue'],Requests:['request',...titleNews,'queue'],Users:['request'],'Cutoff Unmet':[...titleNews,'queue'],
 Indexers:['indexer'],'Media Management':['rootfolder'],'Download Clients':['downloadclient'],'Import Lists':['importlist'],Connect:['notification'],Metadata:['metadata'],Tags:[...titleNews,'indexer','downloadclient','importlist','notification'],
 System:['health','task'],Status:['health','task'],Tasks:['task','command','commands'],Backup:['task','commands'],Events:[...titleNews,'queue','task']
}
let line,linked=false,lineTries=0,behind=false,refreshTimer,refreshed=0,refreshTook=0,redraw,staged=null
function listen(){
 if(line)return
 line=new WebSocket(location.origin.replace(/^http/,'ws')+BASE+'/live')
 // Something may have changed while there was no connection.
 line.onopen=()=>{linked=true;if(lineTries){behind=true;refreshSoon();connectedAgain()}lineTries=0}
 line.onmessage=e=>{
  for(const text of e.data.split('\x1e').filter(Boolean)){
   const news=JSON.parse(text)
   if(news.changed?.includes('request'))countRequests()
   if(news.changed?.includes('bell'))readBell()
   if(news.type===6)line.send('{"type":6}\x1e')
   if(news.changed?.some(n=>follows[page]?.includes(n))){behind=true;refreshSoon()}
   if(news.changed?.some(n=>signNews.includes(n)))readSigns(news.changed.some(n=>healthNews.includes(n)))
  }
 }
 // As upstream does it: a try every ten seconds at least, and a window after three minutes.
 line.onclose=()=>{line=undefined;linked=false;lostSince||=Date.now();if(Date.now()-lostSince>180000)connectionLost();setTimeout(listen,Math.min(10000,2000*2**lineTries++))}
}
// Whether drawing the page again would disturb the person.
function busy(){
 const at=document.activeElement
 return document.hidden||$('modal').open||saving||unsaved()||!!document.querySelector('#panel .menu:popover-open')||!!document.querySelector('.details:popover-open')||!!at?.closest?.('article')&&at.matches('input,select,textarea')&&at.type!=='checkbox'&&!at.closest('.addbar')
}
// Many changes at once, such as a running scan, are shown together, and less often if drawing takes long.
function refreshSoon(){
 if(refreshTimer)return
 refreshTimer=setTimeout(async function look(){
  refreshTimer=undefined
  if(!behind)return
  if(busy()){refreshTimer=setTimeout(look,1000);return}
  const from=Date.now();behind=false
  try{await (redraw?redraw():render(true))}catch{/* the next change tries again */}
  refreshed=Date.now();refreshTook=refreshed-from
 },Math.max(300,refreshed+Math.max(2000,3*refreshTook)-Date.now()))
}
// A refresh is drawn aside and then takes the place of what was there, so that nothing flickers or jumps.
const pageParts=['tools','panel','results','paging']
function stage(){staged=Object.fromEntries(pageParts.map(k=>[k,el('div')]))}
function unveil(){
 const fresh=staged;staged=null
 const places=pageParts.flatMap(k=>[...$(k).querySelectorAll('.scroll')].map(n=>n.scrollLeft)),pictures=new Map()
 for(const k of pageParts)for(const img of $(k).querySelectorAll('img[data-poster]'))if(img.src)pictures.set(img.dataset.poster,img)
 for(const k of pageParts){
  for(const img of fresh[k].querySelectorAll('img[data-poster]')){
   const old=pictures.get(img.dataset.poster)
   if(old&&!img.src){pictures.delete(img.dataset.poster);posterObserver.unobserve(img);img.replaceWith(old)}
  }
  $(k).replaceChildren(...fresh[k].childNodes)
 }
 pageParts.flatMap(k=>[...$(k).querySelectorAll('.scroll')]).forEach((n,i)=>{n.scrollLeft=places[i]||0})
}
