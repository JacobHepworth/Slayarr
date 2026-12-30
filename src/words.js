// Words
// Translates the page's own text as it appears. The dictionary is keyed by the English text, in which {n}
// stands for a number and {x} for anything. Names of titles, releases and files are left alone.
let wordsFor,wordPatterns=[],spoken=new Map()
const names=new Set(),written=new WeakMap()
// Remembers the titles in an answer from the server, so that a film called Family keeps its name.
function keepNames(data){
 if(data&&typeof data==='object')for(const [key,value] of Object.entries(data))
  if(typeof value==='string'){if(key==='title'||key==='series')names.add(value.trim())}else keepNames(value)
 return data
}
function say(text){
 const words=prefs?.words,key=text?.trim()
 if(!words||!key||names.has(key))return text
 if(wordsFor!==words){
  wordsFor=words;spoken=new Map()
  wordPatterns=Object.keys(words).filter(k=>/\{[nx]\}/.test(k)).sort((a,b)=>b.replace(/\{[nx]\}/g,'').length-a.replace(/\{[nx]\}/g,'').length).map(k=>[RegExp('^'+k.replace(/[.*+?^$()|[\]\\]/g,'\\$&').replaceAll('{n}','([\\d.,:\\-–]+(?:, \\d+)*)').replaceAll('{x}','(.*?)')+'$','s'),k])
 }
 let found=spoken.get(key)
 if(found===undefined){
  found=Object.hasOwn(words,key)?words[key]:key
  if(found===key)for(const [pattern,k] of wordPatterns){
   const m=key.match(pattern);if(!m)continue
   // A translation may put the values in another order, but those of one kind keep theirs.
   const values={n:[],x:[]};[...k.matchAll(/\{([nx])\}/g)].forEach((h,i)=>values[h[1]].push(m[i+1]))
   found=words[k].replace(/\{([nx])\}/g,(_,kind)=>values[kind].shift());break
  }
  if(spoken.size>2000)spoken.clear()
  spoken.set(key,found)
 }
 return found===key?text:text.replace(key,()=>found)
}
// What this wrote is not translated again, even if it is an English phrase as well.
function once(node,slot,text){
 const mine=written.get(node)??{}
 if(mine[slot]===text)return text
 written.set(node,{...mine,[slot]:say(text)})
 return written.get(node)[slot]
}
function sayIn(node){
 if(node.nodeType===3){
  const parent=node.parentElement
  if(parent&&!parent.closest('td.title,pre,code,textarea,script,style,[data-raw]')){const t=once(node,'',node.data);if(t!==node.data)node.data=t}
  return
 }
 if(node.nodeType!==1)return
 for(const name of ['placeholder','title','aria-label'])if(node.hasAttribute(name)){const v=node.getAttribute(name),t=once(node,name,v);if(t!==v)node.setAttribute(name,t)}
 for(const child of node.childNodes)sayIn(child)
}
function watchWords(){
 new MutationObserver(changes=>{if(Object.keys(prefs?.words??{}).length)for(const c of changes)for(const n of c.addedNodes)sayIn(n)}).observe(document.documentElement,{childList:true,subtree:true})
 for(const name of ['confirm','alert','prompt']){const ask=window[name].bind(window);window[name]=(text,...more)=>ask(say(text),...more)}
}
watchWords()
// End of words
