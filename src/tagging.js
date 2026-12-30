// Settings → Tags: the tags with everything that uses them, and the rules that add tags.
const usedBy=u=>u.names.length+' '+(u.names.length===1?u.one:u.many)
function tagWindow(t){
 const gone=button('Remove',()=>leave('tag',t.title,'delete-tag',{id:t.id}));gone.disabled=t.uses.length>0
 if(gone.disabled)gone.title='A tag that is in use can’t be removed'
 popup('Tag Details • '+t.title,...t.uses.length?t.uses.flatMap(u=>{const list=el('ul');list.append(...u.names.map(n=>raw(el('li',n))));return [el('h3',u.title),list]}):[el('p','Nothing uses this tag, so it can be removed.')],actions(gone,button('Close',()=>$('modal').close())))
}
function tagName(i={}){popup(i.id?'Rename Tag':'Create Tag',asking(form([['title','Label',i.title,'text',true]],'Save',d=>change('save-tag',i.id?{...d,id:i.id}:d))))}
async function tagsPage(gen){
 const [rows,rules]=await Promise.all([api('tag-uses'),api('tag-rules')]);if(gen!==seq)return
 tool('Add','Create Tag',()=>tagName());tool('Add','Add Movie Rule',()=>tagRuleEditor());tool('Add','Add Series Rule',()=>tagRuleEditor({kind:'episode'}));tool('Refresh','Apply Rules',()=>change('apply-tags'))
 $('panel').append(el('h1','Tags'),el('p','Tags join titles to profiles, indexers, clients, lists and connections, for movies and series alike. A new name counts everywhere at once. Only tags that nothing uses can be removed.'))
 const cards=el('div','','cards'),ruled=el('div','','cards')
 cards.append(...rows.map(t=>{
  const gone=button('Remove',()=>leave('tag',t.title,'delete-tag',{id:t.id}));gone.disabled=t.uses.length>0;if(gone.disabled)gone.title='A tag that is in use can’t be removed'
  return block('card',block('cardhead',raw(link(t.title,()=>tagWindow(t)))),block('cardbody',t.uses.length?block('labels',...t.uses.map(u=>badge(usedBy(u)))):el('small','No links')),actions(button('Details',()=>tagWindow(t)),button('Rename',()=>tagName(t)),gone))
 }))
 ruled.append(...rules.map(r=>block('card',block('cardhead',raw(link(r.title,()=>tagRuleEditor(r))),badge({movie:'Movies',episode:'Series'}[r.kind]||'Movies and series')),
  block('cardbody',raw(el('small','Adds: '+r.tag)),block('labels',...r.specifications.map(s=>raw(badge(s.name,s.required?'bad':s.negate?'':'blue')))),r.remove?el('small','Removes its tags from titles that do not match'):''),
  actions(button('Edit',()=>tagRuleEditor(r)),button('Clone',()=>tagRuleEditor({...r,id:undefined,title:r.title+' - Copy'})),button('Remove',()=>leave('tag rule',r.title,'delete-tag-rule',{id:r.id}))))))
 $('results').append(rows.length?cards:el('p','There are no tags yet.'),actions(button('Create Tag',()=>tagName(),'primary')),
  el('h2','Auto Tagging'),el('p','Every matching rule adds its tags to new, edited and refreshed titles. Apply Rules does this at once for all titles.'),rules.length?ruled:el('p','There are no rules yet.'),actions(button('Add Movie Rule',()=>tagRuleEditor()),button('Add Series Rule',()=>tagRuleEditor({kind:'episode'}))))
}
