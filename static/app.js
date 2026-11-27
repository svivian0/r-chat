'use strict';
const $ = (s, root = document) => root.querySelector(s);
const $$ = (s, root = document) => [...root.querySelectorAll(s)];
const escape = value => String(value ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const initials = name => escape((name || '?').trim().split(/\s+/).slice(0,2).map(v => v[0]).join('').toUpperCase());
const avatar = (id, name, hasAvatar) => `<span class="avatar">${hasAvatar ? `<img src="/api/users/${Number(id)}/avatar" alt="">` : initials(name)}</span>`;
const time = value => new Date(value * 1000).toLocaleString('pt-BR', {day:'2-digit',month:'short',hour:'2-digit',minute:'2-digit'});
let user, shops = [], conversations = [], active = {}, stream, authMode = 'login', navigation = 0, toastTimer, refreshTimer;
let messageCache = [], hasOlder = false;
function toast(message) { const box = $('#toast'); box.textContent = message; box.hidden = false; clearTimeout(toastTimer); toastTimer = setTimeout(() => box.hidden = true, 5000); }
function setTheme(theme) { document.documentElement.dataset.theme = theme; localStorage.setItem('coffee-theme', theme); $$('.theme-toggle').forEach(b => { b.textContent = theme === 'dark' ? '☀' : '◐'; b.setAttribute('aria-label', theme === 'dark' ? 'Ativar tema claro' : 'Ativar tema escuro'); }); }
setTheme(localStorage.getItem('coffee-theme') || (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'));
$$('.theme-toggle').forEach(b => b.addEventListener('click', () => setTheme(document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark')));
async function api(path, method = 'GET', data) {
 const response = await fetch(path, {method, credentials:'same-origin', headers: {'Content-Type':'application/json', 'X-Requested-With':'coffee'}, ...(data === undefined ? {} : {body:JSON.stringify(data)})});
 const result = await response.json().catch(() => ({}));
 if (!response.ok) { if (response.status === 401 && user) showAuth(); throw new Error(result.error || `Não foi possível concluir (${response.status}).`); }
 return result;
}
function showAuth() { user = null; stream?.close(); $('#app-view').hidden = true; $('#auth-view').hidden = false; $('#modal').close(); }
function switchAuth() {
 authMode = authMode === 'login' ? 'register' : 'login'; const register = authMode === 'register';
 $('#name-label').hidden = !register; $('#name-label input').required = register;
 $('#password-help').hidden = !register; $('#auth-title').textContent = register ? 'Encontre seu lugar.' : 'Que bom ter você aqui.';
 $('#auth-subtitle').textContent = register ? 'Crie sua conta e puxe uma cadeira.' : 'Entre e encontre sua próxima boa conversa.';
 $('#auth-submit').textContent = register ? 'Criar minha conta' : 'Entrar no Coffee Chat';
 $('#switch-label').textContent = register ? 'Já tem uma conta?' : 'Ainda não tem uma conta?'; $('#switch-auth').textContent = register ? 'Entre aqui' : 'Crie a sua';
 $('#auth-form [name=password]').autocomplete = register ? 'new-password' : 'current-password'; $('#auth-form [name=password]').minLength = register ? 12 : 1; $('#auth-error').textContent = '';
}
$('#switch-auth').addEventListener('click', switchAuth);
$('#auth-form').addEventListener('submit', async event => {
 event.preventDefault(); const button = $('#auth-submit'); button.disabled = true; $('#auth-error').textContent = '';
 try { const data = Object.fromEntries(new FormData(event.currentTarget)); await api(`/api/${authMode}`, 'POST', data); event.target.reset(); await enterApp(); }
 catch (error) { $('#auth-error').textContent = error.message; } finally { button.disabled = false; }
});
async function enterApp() {
 user = await api('/api/me'); $('#auth-view').hidden = true; $('#app-view').hidden = false; renderUser();
 await loadLists(); await route(); connect();
}
function renderUser() { $('#user-avatar').innerHTML = user.has_avatar ? `<img src="/api/users/${user.id}/avatar" alt="">` : initials(user.name); $('#user-name').textContent = user.name; $('#user-handle').textContent = `@${user.handle}${user.is_master ? ' · Master' : ''}`; }
async function loadLists() { const data = await Promise.all([api('/api/shops'),api('/api/conversations')]); shops = data[0]; conversations = data[1]; renderSidebar(); }
function renderSidebar() {
 $('#my-shops').innerHTML = shops.filter(s => s.role).map(s => `<button class="side-room ${active.shop?.id === s.id ? 'selected' : ''}" data-shop="${s.id}"><span class="mini-icon">♨</span><span>${escape(s.name)}</span></button>`).join('') || '<p class="side-empty">Sua próxima mesa está por aqui.</p>';
 $('#dm-list').innerHTML = conversations.map(c => `<button class="side-room ${active.dm?.id === c.id ? 'selected' : ''}" data-dm="${c.id}">${avatar(c.user_id,c.name,c.has_avatar)}<span>${escape(c.name)}</span></button>`).join('') || '<p class="side-empty">Uma conversa começa com um olá.</p>';
 $('#nav-explore').classList.toggle('selected', active.kind === 'explore');
}
function navigate(hash) { $('#sidebar').classList.remove('open'); if (location.hash === hash) route().catch(e => toast(e.message)); else location.hash = hash; }
window.addEventListener('hashchange', () => { if(user) route().catch(e => toast(e.message)); });
$('#nav-explore').addEventListener('click', () => navigate('#explore'));
$('#menu-toggle').addEventListener('click', () => $('#sidebar').classList.toggle('open'));
document.addEventListener('click', e => { if (e.target.closest('#main-content') || e.target.closest('.topbar') && !e.target.closest('#menu-toggle')) $('#sidebar').classList.remove('open'); });
$('#sidebar').addEventListener('click', e => { const shop=e.target.closest('[data-shop]'), dm=e.target.closest('[data-dm]'); if(shop) navigate(`#shop/${shop.dataset.shop}`); if(dm) navigate(`#dm/${dm.dataset.dm}`); });
$('#logout').addEventListener('click', async () => { try { await api('/api/logout','POST',{}); showAuth(); } catch(e) { toast(e.message); } });
function connect() {
 stream?.close(); stream = new EventSource('/api/events');
 stream.addEventListener('open', () => $('#connection').textContent = 'Conectado · conversas em tempo real');
 stream.addEventListener('error', () => $('#connection').textContent = 'Reconectando…');
 stream.addEventListener('expired', () => { showAuth(); toast('Sua sessão terminou. Entre novamente.'); });
 stream.addEventListener('change', () => {clearTimeout(refreshTimer);refreshTimer=setTimeout(refreshActive,180);});
 stream.addEventListener('ready',refreshActive); stream.addEventListener('resync', refreshActive);
}
async function refreshActive() {
 if(!user) return;
 const version=navigation;
 try {
  await loadLists(); if(version!==navigation) return;
  if(active.shop) { const updated=shops.find(s=>s.id===active.shop.id); if(!updated) {navigate('#explore');toast('Este Coffee Shop foi apagado.');return;} const permissionChanged=updated.role!==active.shop.role;active.shop=updated;if(permissionChanged){await route();return;} }
  if(active.kind==='explore') renderShopCards($('#search')?.value || '');
  if(active.kind==='shop') await loadThreads();
  if(active.kind==='thread' || active.kind==='dm') await loadMessages();
 } catch(e) {toast(e.message);}
}
async function route() {
 const version=++navigation; active={}; messageCache=[];
 const parts=location.hash.replace(/^#/, '').split('/'); const main=$('#main-content');
 main.innerHTML='<div class="empty-state">Sua mesa está sendo preparada…</div>';
 if(parts[0]==='shop' && /^\d+$/.test(parts[1] || '')) {
  const shop=shops.find(s=>s.id===Number(parts[1])); if(!shop){navigate('#explore');return;}
  if(parts[2]==='thread' && /^\d+$/.test(parts[3] || '')) {
   let threads=await api(`/api/shops/${shop.id}/threads`);
   // Resolve older topic titles without exposing an unrelated room's messages.
   let thread=threads.find(t=>t.id===Number(parts[3]));
   if(!thread){threads=await api(`/api/shops/${shop.id}/threads?before=${Number(parts[3])+1}`);thread=threads.find(t=>t.id===Number(parts[3]));}
   if(version!==navigation)return;
   if(!thread){navigate(`#shop/${shop.id}`);return;}
   active={kind:'thread',shop,thread};renderChat();await loadMessages(true);
  } else {active={kind:'shop',shop};renderShop();await loadThreads();}
 } else if(parts[0]==='dm' && /^\d+$/.test(parts[1] || '')) {
  const dm=conversations.find(c=>c.id===Number(parts[1]));if(!dm){navigate('#explore');return;}
  active={kind:'dm',dm};renderChat();await loadMessages(true);
 } else {active={kind:'explore'};renderExplore();}
 if(version!==navigation)return;
 $('#breadcrumb').textContent = active.shop?.name || (active.dm ? `@${active.dm.handle}` : 'Explorar'); renderSidebar();
}
function renderExplore() {
 $('#main-content').innerHTML=`<div class="hero"><div><span class="eyebrow">SEMPRE TEM UMA MESA PARA VOCÊ</span><h1>Encontre sua Coffee Shop.</h1><p>Entre, puxe uma cadeira e converse sobre o que você gosta.</p></div><button class="button primary" id="create-shop">＋ Criar Coffee Shop</button></div><div class="welcome-banner"><span class="banner-icon" aria-hidden="true">♨</span><div><h3>Uma pausa para boas conexões.</h3><p>Cafeterias temáticas, ideias compartilhadas e conversas sem pressa.</p></div><span class="banner-tag">Sinta-se em casa</span></div><div class="section-toolbar"><h2>Explore as cafeterias <small id="shop-count"></small></h2><input id="search" class="search" type="search" aria-label="Buscar cafeterias" placeholder="Buscar por nome ou tema…"></div><div class="shop-grid" id="shop-grid"></div>`;
 $('#search').addEventListener('input', e=>renderShopCards(e.target.value));renderShopCards();
}
function renderShopCards(search='') {
 if(!$('#shop-grid'))return;
 const visible=shops.filter(s=>`${s.name} ${s.theme} ${s.description}`.toLocaleLowerCase('pt-BR').includes(search.toLocaleLowerCase('pt-BR')));
 $('#shop-count').textContent=`${visible.length} ${visible.length===1?'espaço':'espaços'}`;
 $('#shop-grid').innerHTML=visible.map(s=>{
 const n=s.id%3;return `<article class="shop-card"><div class="card-art ${['peach','lavender',''][n]}"><span class="card-label">${escape(s.theme)}</span><span class="card-symbol" aria-hidden="true">${['♧','{ }','♨'][n]}</span></div><div class="card-body"><h3>${escape(s.name)}</h3><p>${escape(s.description)}</p><div class="card-meta"><span>♧ ${s.member_count} ${s.member_count===1?'pessoa':'pessoas'}</span><span>◌ ${s.thread_count} ${s.thread_count===1?'tópico':'tópicos'}</span></div><div class="card-bottom"><span class="role-tag">${s.role==='admin'?'✧ Você administra':s.role?'Sua mesa está aqui':'Aberto para você'}</span><button class="button secondary" data-open-shop="${s.id}">${s.role?'Abrir cafeteria':'Conhecer'}</button></div></div></article>`;
 }).join('') || empty('Nenhuma cafeteria por aqui.',search?'Tente outro nome ou tema.':'Que tal criar o primeiro espaço?');
}
function empty(title,description) {return `<div class="empty-state"><div class="empty-icon">♨</div><h3>${escape(title)}</h3><p>${escape(description)}</p></div>`;}
function canModerate() {return user?.is_master || active.shop?.role==='admin';}
function renderShop() {
 const s=active.shop;
 $('#main-content').innerHTML=`<div class="shop-header"><button class="text-button" id="back-explore">Todas as cafeterias</button><div class="hero"><div><span class="pill">${escape(s.theme)}</span><h1>${escape(s.name)}</h1><p>${escape(s.description)}</p></div><span class="muted">${s.member_count} ${s.member_count===1?'pessoa':'pessoas'} nesta mesa</span></div><div class="shop-actions">${s.role?'<button class="button primary" id="new-thread">＋ Iniciar tópico</button><button class="button" id="members">Ver membros</button>':'<button class="button primary" id="join-shop">Participar da cafeteria</button>'}${canModerate()?'<button class="button danger" id="delete-shop">Apagar cafeteria</button>':''}</div></div><div class="section-toolbar"><h2>Conversas da mesa</h2><span class="muted">Um assunto, muitas perspectivas.</span></div><div class="thread-list" id="thread-list"></div><button class="button load-older" id="older-threads" hidden>Ver tópicos anteriores</button>`;
}
let threadCursor;
async function loadThreads(older=false) {
 if(active.kind!=='shop')return;const version=navigation;
 const rows=await api(`/api/shops/${active.shop.id}/threads${older?`?before=${threadCursor}`:''}`);if(version!==navigation)return;
 const html=rows.map(t=>`<button class="thread-card" data-thread="${t.id}">${avatar(t.author_id,t.name,t.has_avatar)}<span class="thread-content"><h3>${escape(t.title)}</h3><p>${escape(t.preview || 'O início de uma boa conversa.')}</p><span class="thread-meta">@${escape(t.handle)} · ${escape(time(t.created_at))}</span></span><span class="thread-count">◌ ${t.message_count}</span></button>`).join('');
 if(older) $('#thread-list').insertAdjacentHTML('beforeend',html);else $('#thread-list').innerHTML=html || empty('A primeira conversa é sua.','Inicie um tópico e compartilhe uma ideia com a mesa.');
 threadCursor=rows.at(-1)?.id;$('#older-threads').hidden=rows.length<50;
}
function renderChat() {
 const dm=active.kind==='dm'; const title=dm?active.dm.name:active.thread.title;
 $('#main-content').innerHTML=`<div class="chat-heading">${dm?`${avatar(active.dm.user_id,title,active.dm.has_avatar)}`:'<button class="icon-button" id="back-shop" aria-label="Voltar à cafeteria">‹</button>'}<div><h1>${escape(title)}</h1><p>${dm?`Conversa privada com @${escape(active.dm.handle)} · somente vocês têm acesso`:`${escape(active.shop.name)} · tópico iniciado por @${escape(active.thread.handle)}`}</p></div></div><div class="messages" id="messages" aria-label="Mensagens da conversa"><button class="button load-older" id="older-messages" hidden>Carregar mensagens anteriores</button><div id="message-list"></div></div>${dm||active.shop.role?'<form id="message-form" class="composer"><label class="help" for="message-body">Sua mensagem</label><textarea id="message-body" name="body" placeholder="O que você está pensando?" required maxlength="4000" aria-label="Sua mensagem"></textarea><div class="composer-bottom"><small>Seja gentil. Toda boa conversa começa com respeito.</small><button class="button primary">Enviar mensagem</button></div></form>':'<div class="composer"><p class="muted">Participe desta cafeteria para entrar na conversa.</p><button class="button primary" id="join-shop">Participar da cafeteria</button></div>'}`;
 $('#message-form')?.addEventListener('submit',sendMessage);
 $('#message-body')?.addEventListener('keydown',e=>{if((e.ctrlKey||e.metaKey)&&e.key==='Enter'){e.preventDefault();$('#message-form').requestSubmit();}});
}
function messagesPath(){return active.kind==='dm'?`/api/conversations/${active.dm.id}/messages`:`/api/threads/${active.thread.id}/messages`;}
async function loadMessages(initial=false,older=false) {
 const version=navigation, path=messagesPath(), box=$('#messages');if(!box)return;
 const nearBottom=box.scrollHeight-box.scrollTop-box.clientHeight<100;
 const rows=await api(path+(older&&messageCache.length?`?before=${messageCache[0].id}`:''));if(version!==navigation)return;
 const height=box.scrollHeight,scroll=box.scrollTop;
 if(older){messageCache=[...rows.reverse(),...messageCache];hasOlder=rows.length===60;}
 else {const latest=rows.reverse();messageCache=initial?latest:[...messageCache.filter(m=>m.id<(latest[0]?.id || 0)),...latest];if(initial)hasOlder=rows.length===60;}
 $('#message-list').innerHTML=messageCache.map(m=>`<article class="message ${m.author_id===user.id?'own-message':''}">${avatar(m.author_id,m.name,m.has_avatar)}<div class="message-content"><div class="message-header"><strong>${escape(m.name)}</strong><span>@${escape(m.handle)}</span><time>${escape(time(m.created_at))}</time>${active.kind==='thread'&&canModerate()?`<button class="delete-message" data-delete-message="${m.id}">Apagar</button>`:''}</div><p class="message-body">${escape(m.body)}</p></div></article>`).join('') || empty('Diga um olá.','Este é o começo da conversa.');
 $('#older-messages').hidden=!hasOlder;
 if(older)box.scrollTop=scroll+(box.scrollHeight-height);else if(initial||nearBottom)box.scrollTop=box.scrollHeight;else box.scrollTop=scroll;
}
async function sendMessage(e) {
 e.preventDefault();const form=e.currentTarget,button=$('button',form),field=$('textarea',form),body=field.value,version=navigation,path=messagesPath();if(!body.trim())return;button.disabled=true;
 try{await api(path,'POST',{body});if(version===navigation){field.value='';await loadMessages();$('#messages').scrollTop=$('#messages').scrollHeight;field.focus();}}
 catch(error){toast(error.message);}finally{button.disabled=false;}
}
function modal(title,html,onSubmit) {
 $('#modal-title').textContent=title;$('#modal-content').innerHTML=html;$('#modal').showModal();
 const form=$('form',$('#modal-content'));
 if(form&&onSubmit)form.addEventListener('submit',async e=>{
 e.preventDefault();const button=$('[type=submit]',form);button.disabled=true;$('.form-error',form).textContent='';
 try{await onSubmit(Object.fromEntries(new FormData(form)));}catch(error){$('.form-error',form).textContent=error.message;}finally{button.disabled=false;}
 });
}
function actions(label){return `<p class="form-error" role="alert"></p><div class="modal-actions"><button type="button" class="button" data-close-modal>Cancelar</button><button type="submit" class="button primary">${label}</button></div>`;}
$('#close-modal').addEventListener('click',()=>$('#modal').close());
$('#modal').addEventListener('click',e=>{if(e.target.closest('[data-close-modal]'))$('#modal').close();});
function createShop(){modal('Sua própria Coffee Shop',`<p class="modal-copy">Crie um lugar para reunir pessoas em torno de um assunto.</p><form><label>Nome da cafeteria<input name="name" required minlength="3" maxlength="60" placeholder="Ex.: Café dos Astronautas"></label><label>Tema<input name="theme" required minlength="2" maxlength="40" placeholder="Ex.: Ciência & Espaço"></label><label>Sobre esta mesa<textarea name="description" required maxlength="300" placeholder="O que vocês vão conversar por aqui?"></textarea></label>${actions('Criar cafeteria')}</form>`,async data=>{const result=await api('/api/shops','POST',data);$('#modal').close();await loadLists();navigate(`#shop/${result.id}`);toast('Sua cafeteria está de portas abertas.');});}
$('#sidebar-create').addEventListener('click',createShop);
function newDm(){modal('Uma conversa, só entre vocês',`<p class="modal-copy">Digite o @ da pessoa com quem você quer conversar.</p><form><label>Identificador<input name="handle" required minlength="3" maxlength="25" placeholder="@usuario" autocomplete="off"></label>${actions('Abrir conversa')}</form>`,async data=>{const result=await api('/api/conversations','POST',data);$('#modal').close();await loadLists();navigate(`#dm/${result.id}`);});}
$('#new-dm').addEventListener('click',newDm);
function newThread(){const shop=active.shop.id;modal('Coloque um assunto na mesa',`<form><label>Título<input name="title" required minlength="3" maxlength="120" placeholder="Sobre o que vamos conversar?"></label><label>Sua primeira mensagem<textarea name="body" required maxlength="4000" placeholder="Compartilhe sua ideia…"></textarea></label>${actions('Iniciar conversa')}</form>`,async data=>{const result=await api(`/api/shops/${shop}/threads`,'POST',data);$('#modal').close();navigate(`#shop/${shop}/thread/${result.id}`);});}
function deleteShop(){const shop=active.shop;modal('Apagar esta cafeteria?',`<p class="modal-copy">Todos os tópicos e mensagens de <strong>${escape(shop.name)}</strong> serão apagados permanentemente.</p><form><label>Digite o nome da cafeteria para confirmar<input name="confirmation" required autocomplete="off"></label>${actions('Apagar permanentemente')}</form>`,async data=>{if(data.confirmation!==shop.name)throw new Error('O nome precisa ser exatamente igual.');await api(`/api/shops/${shop.id}`,'DELETE');$('#modal').close();await loadLists();navigate('#explore');toast('Cafeteria apagada.');});}
async function showMembers(){const shop=active.shop.id,allowed=canModerate();const members=await api(`/api/shops/${shop}/members`);modal('Pessoas nesta mesa',`<div>${members.map(m=>`<div class="member-row"><div class="member-person">${avatar(m.id,m.name,m.has_avatar)}<div><strong>${escape(m.name)}</strong><small>@${escape(m.handle)} · ${m.role==='admin'?'Administrador':'Membro'}</small></div></div>${allowed?`<button class="button" data-member="${m.id}" data-role="${m.role==='admin'?'member':'admin'}" data-member-shop="${shop}">${m.role==='admin'?'Tornar membro':'Tornar adm'}</button>`:''}</div>`).join('')}</div><p class="help">Toda cafeteria mantém ao menos um administrador.</p>`);}
$('#modal-content').addEventListener('click',async e=>{const b=e.target.closest('[data-member]');if(!b)return;b.disabled=true;try{await api(`/api/shops/${b.dataset.memberShop}/members/${b.dataset.member}`,'PATCH',{role:b.dataset.role});$('#modal').close();await loadLists();await route();await showMembers();}catch(error){toast(error.message);}finally{b.disabled=false;}});
$('#profile-button').addEventListener('click',()=>{
 modal('Seu lugar no Coffee Chat',`<section class="avatar-picker"><div id="avatar-preview">${avatar(user.id,user.name,user.has_avatar)}</div><div><label for="avatar-file">Foto de perfil</label><input id="avatar-file" type="file" accept=".jpg,.jpeg,image/jpeg,image/png,image/gif,image/webp"><p class="help">JPG, JPEG, PNG, GIF ou WebP · imagens grandes são reduzidas automaticamente</p><button type="button" class="text-button" id="remove-avatar" ${user.has_avatar?'':'hidden'}>Remover foto</button></div></section><form id="profile-form"><label>Seu nome<input name="name" value="${escape(user.name)}" required maxlength="60"></label><label>Seu identificador<input name="handle" value="${escape(user.handle)}" required pattern="[a-zA-Z0-9_]{3,24}" maxlength="24"></label><p class="help">Compartilhe seu @ para receber mensagens privadas.</p>${user.is_master?'<p class="pill">ADM Master · moderação global de cafeterias</p>':''}${actions('Salvar perfil')}</form><section class="profile-section"><h3>Trocar senha local</h3><form id="password-form"><label>Senha atual<input type="password" name="current_password" autocomplete="current-password" required maxlength="128"></label><label>Nova senha<input type="password" name="new_password" autocomplete="new-password" required minlength="12" maxlength="128"></label><p class="help">A troca encerra todas as sessões. Contas Google usam a segurança do Google.</p><p class="form-error" role="alert"></p><button type="submit" class="button">Trocar senha</button></form></section>`,async data=>{await api('/api/me','PATCH',data);user=await api('/api/me');renderUser();$('#modal').close();await refreshActive();toast('Perfil atualizado.');});
 async function prepareAvatar(file) {
  if(file.size <= 1024 * 1024) return file;
  let bitmap;
  try { bitmap = await createImageBitmap(file); }
  catch { throw new Error('O arquivo escolhido não é uma imagem válida.'); }
  const canvas = document.createElement('canvas');
  const scale = Math.min(1, 1200 / Math.max(bitmap.width, bitmap.height));
  canvas.width = Math.max(1, Math.round(bitmap.width * scale));
  canvas.height = Math.max(1, Math.round(bitmap.height * scale));
  const context = canvas.getContext('2d');
  context.fillStyle = '#fff';
  context.fillRect(0, 0, canvas.width, canvas.height);
  context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  bitmap.close();
  for (const quality of [0.85, 0.7, 0.5]) {
   const blob = await new Promise(resolve => canvas.toBlob(resolve, 'image/jpeg', quality));
   if (blob?.size && blob.size <= 2 * 1024 * 1024) return blob;
  }
  throw new Error('Não foi possível reduzir a imagem. Tente uma foto menor.');
 }
 $('#avatar-file').addEventListener('change',async e=>{
  const file=e.target.files?.[0];if(!file)return;
  if(typeof user.has_avatar !== 'boolean'){toast('O servidor em execução é uma versão antiga. Reinicie o Coffee Chat para habilitar fotos de perfil.');e.target.value='';return;}
  e.target.disabled=true;
  try {
   const image=await prepareAvatar(file);
   let response;
   try { response=await fetch('/api/me/avatar',{method:'POST',credentials:'same-origin',headers:{'Content-Type':image.type || 'application/octet-stream','X-Requested-With':'coffee'},body:image}); }
   catch { throw new Error('Não foi possível conectar ao servidor para enviar a foto.'); }
   const result=await response.json().catch(()=>({}));
   if(!response.ok) {
    if(response.status===404 || response.status===405) throw new Error('O servidor em execução ainda não aceita o envio de fotos. Reinicie o Coffee Chat com a versão atualizada.');
    if(response.status===413) throw new Error('A foto excedeu o limite aceito pelo servidor.');
    throw new Error(result.error||`Não foi possível enviar a foto (HTTP ${response.status}).`);
   }
   user=await api('/api/me');messageCache.forEach(m=>{if(m.author_id===user.id)m.has_avatar=true;});
   renderUser();$('#avatar-preview').innerHTML=avatar(user.id,user.name,user.has_avatar);
   $('#remove-avatar').hidden=false;await refreshActive();toast('Foto de perfil atualizada.');
  } catch(error) {toast(error.message);} finally {e.target.disabled=false;e.target.value='';}
 });
 $('#remove-avatar').addEventListener('click',async e=>{e.target.disabled=true;try{await api('/api/me/avatar','DELETE');user=await api('/api/me');messageCache.forEach(m=>{if(m.author_id===user.id)m.has_avatar=false;});renderUser();$('#avatar-preview').innerHTML=avatar(user.id,user.name,false);e.target.hidden=true;await refreshActive();toast('Foto de perfil removida.');}catch(error){toast(error.message);}finally{e.target.disabled=false;}});
 $('#password-form').addEventListener('submit',async e=>{e.preventDefault();const form=e.currentTarget,b=$('button',form);b.disabled=true;try{await api('/api/password','POST',Object.fromEntries(new FormData(form)));showAuth();toast('Senha alterada. Entre novamente.');}catch(error){$('.form-error',form).textContent=error.message;}finally{b.disabled=false;}});
});
$('#main-content').addEventListener('click',async e=>{
 const b=e.target.closest('button');if(!b)return;
 try{
 if(b.dataset.openShop)navigate(`#shop/${b.dataset.openShop}`);
 else if(b.dataset.thread)navigate(`#shop/${active.shop.id}/thread/${b.dataset.thread}`);
 else if(b.dataset.deleteMessage){const id=Number(b.dataset.deleteMessage);modal('Apagar mensagem?',`<p class="modal-copy">A mensagem será removida permanentemente desta conversa.</p><form>${actions('Apagar mensagem')}</form>`,async()=>{await api(`/api/messages/${id}`,'DELETE');messageCache=messageCache.filter(m=>m.id!==id);$('#modal').close();await loadMessages();});}
 else if(b.id==='create-shop')createShop();
 else if(b.id==='back-explore')navigate('#explore');
 else if(b.id==='back-shop')navigate(`#shop/${active.shop.id}`);
 else if(b.id==='new-thread')newThread();
 else if(b.id==='delete-shop')deleteShop();
 else if(b.id==='members')await showMembers();
 else if(b.id==='join-shop'){b.disabled=true;await api(`/api/shops/${active.shop.id}/join`,'POST',{});await loadLists();await route();toast('Puxe uma cadeira. Você faz parte desta mesa.');}
 else if(b.id==='older-messages'){b.disabled=true;await loadMessages(false,true);}
 else if(b.id==='older-threads'){b.disabled=true;await loadThreads(true);}
 }catch(error){toast(error.message);}finally{b.disabled=false;}
});
(async()=>{
 try{const config=await api('/api/config');if(!config.google_enabled){$('#google-login').hidden=true;$('#google-note').hidden=false;}await enterApp();}
 catch(e){showAuth();if(!e.message.includes('Entre na sua conta'))toast(e.message);}
 if(new URLSearchParams(location.search).has('auth_error')){toast('Login Google cancelado. Você pode tentar novamente.');history.replaceState({},'',location.pathname+location.hash);}
})();
