// Suggestions
// How far a word is from the closest part of a text: the letters to change, add or leave out, as a share of the word.
function farFrom(word,text){
 if(text===word)return 0
 if(text.includes(word))return .001
 const most=Math.floor(word.length*.3)
 if(!most)return null
 let last=Array(text.length+1).fill(0)
 for(let i=1;i<=word.length;i++){
  const row=[i]
  for(let j=1;j<=text.length;j++)row.push(Math.min(last[j-1]+(word[i-1]!==text[j-1]),last[j]+1,row[j-1]+1))
  if(Math.min(...row)>most)return null
  last=row
 }
 return Math.min(...last)/word.length
}
// Up to ten titles that fit, the best first, each with what fits: its title or another name, its year, an ID or a tag.
// A match counts for more in a short text than in a long one.
function findTitles(rows,term){
 const word=term.trim().toLowerCase(),found=[]
 if(!word)return found
 if(word.length===1)return rows.filter(r=>r.title.toLowerCase().startsWith(word)).slice(0,10).map(row=>({row,key:'title',value:row.title}))
 for(const row of rows){
  const [,name,year]=row.kind==='movie'&&row.title.match(/^(.+) (\d{4})$/)||[,row.title]
  let score=1,first
  for(const [key,values] of [['title',[name]],['original',[row.original]],['names',row.names],['year',[year]],['tvdb',[row.tvdb]],['tmdb',[row.tmdb]],['imdb',[row.imdb]],['wikidata',[row.wikidata]],['tags',(row.tags||'').split(', ')]])
   for(const value of values){
    if(!value)continue
    const text=String(value),far=farFrom(word,text.toLowerCase())
    if(far===null)continue
    first??={key,value:text}
    score*=Math.max(far,Number.EPSILON)**(1/Math.sqrt(text.split(/ +/).length))
   }
  if(first)found.push({row,score,...first})
 }
 return found.sort((a,b)=>a.score-b.score).slice(0,10)
}
// End of suggestions
let ownTitles=null,titlesRead=Promise.resolve(),suggestions=[],suggested=-1,suggestTimer
function readTitles(){
 titlesRead=api('library-titles').then(rows=>{
  const first=!ownTitles
  ownTitles=rows.sort((a,b)=>a.title.localeCompare(b.title))
  if(first&&!$('suggest').hidden)suggest()
 }).catch(()=>{})
}
function closeSuggestions(){
 clearTimeout(suggestTimer);suggestions=[];suggested=-1
 $('suggest').hidden=true;$('suggest').replaceChildren()
 $('term').setAttribute('aria-expanded','false');$('term').removeAttribute('aria-activedescendant')
}
function leaveSearch(){closeSuggestions();$('term').value='';$('term').blur()}
function markSuggestion(n){
 suggested=n
 suggestions.forEach((s,i)=>s.node.setAttribute('aria-selected',String(i===n)))
 const node=suggestions[n]?.node
 if(node){node.scrollIntoView({block:'nearest'});$('term').setAttribute('aria-activedescendant',node.id)}else $('term').removeAttribute('aria-activedescendant')
}
function suggest(){
 clearTimeout(suggestTimer)
 const term=$('term').value.trim()
 closeSuggestions()
 if(!term)return
 const list=$('suggest'),matches=findTitles(ownTitles||[],term)
 const add=(open,...parts)=>{
  const node=block('suggestion',...parts);node.setAttribute('role','option');node.id='suggestion'+suggestions.length
  node.onclick=()=>run(open);suggestions.push({node,open});list.append(node)
 }
 if(matches.length)list.append(el('div','In your library','suggesthead'))
 for(const {row,key,value} of matches){
  const text=block('rowtext',el('strong',row.title));text.dataset.raw=''
  const ids={tmdb:'TMDB ',tvdb:'TheTVDB ',imdb:'IMDb ',wikidata:'Wikidata '}
  if(key==='tags')text.append(badge(value,'blue'));else if(key!=='title'&&key!=='year')text.append(el('small',(ids[key]||'')+value))
  add(()=>openSuggestion(row),poster(row),text,el('small',row.kind==='series'?'Series':'Movie'))
 }
 list.append(el('div','Add New','suggesthead'))
 for(const [target,label] of [['Add Movie','Search for a movie'],['Add Series','Search for a series']]){
  const words=el('small','“'+term+'”');words.dataset.raw=''
  add(()=>{leaveSearch();go(target,term)},block('rowtext',el('strong',label),words))
 }
 list.hidden=false;$('term').setAttribute('aria-expanded','true')
 markSuggestion(-1)
}
function openSuggestion(row){leaveSearch();openTitle(row)}
// Without a choice, this opens the best title. If the library has none, its page offers to add it.
async function acceptSuggestion(){
 const term=$('term').value.trim(),chosen=suggestions[suggested]
 if(!term)return go('Library')
 if(chosen)return chosen.open()
 if(!ownTitles)await titlesRead
 const [best]=findTitles(ownTitles||[],term)
 if(best)return openSuggestion(best.row)
 leaveSearch();go('Library',term)
}
function searchKeys(e){
 if(e.isComposing||e.shiftKey||e.altKey||e.ctrlKey||e.metaKey)return
 if(e.key==='Escape')leaveSearch()
 else if(e.key==='Tab'&&suggestions.length){e.preventDefault();run(acceptSuggestion)}
 else if(['ArrowDown','ArrowUp'].includes(e.key)&&suggestions.length){
  e.preventDefault()
  // One step past either end is the text itself.
  const count=suggestions.length+1
  markSuggestion((suggested+1+(e.key==='ArrowDown'?1:count-1))%count-1)
 }
}
function startSuggestions(){
 const term=$('term'),form=$('global')
 term.onfocus=readTitles
 term.oninput=()=>{clearTimeout(suggestTimer);if(term.value.trim())suggestTimer=setTimeout(suggest,250);else closeSuggestions()}
 term.onkeydown=searchKeys
 term.onblur=()=>{closeSuggestions();term.value=''}
 // A click on a suggestion or the button keeps the text until it is used.
 form.onmousedown=e=>{if(e.target!==term)e.preventDefault()}
 form.onsubmit=e=>{e.preventDefault();run(acceptSuggestion)}
 document.addEventListener('keydown',e=>{
  if(e.key!=='s'||e.altKey||e.ctrlKey||e.metaKey||$('modal').open||e.target.closest?.('input,select,textarea,[contenteditable]'))return
  e.preventDefault();term.focus()
 })
}
