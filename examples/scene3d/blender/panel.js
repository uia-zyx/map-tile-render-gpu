(() => {
  'use strict';
  const $ = id => document.getElementById(id);
  const token = new URLSearchParams(location.hash.slice(1)).get('token') || sessionStorage.getItem('rustmap-blender-token');
  if (location.hash) history.replaceState(null, '', location.pathname);
  if (token) sessionStorage.setItem('rustmap-blender-token', token);
  let capabilities = null, job = {state: 'idle'}, lastResult = null, previewURLs = [], pending = false;
  const labels = {idle:'Готов к запуску',running:'Рендер выполняется…',cancelling:'Остановка…',rendered:'Рендер готов',failed:'Ошибка рендера',cancelled:'Рендер отменён'};
  async function api(path, body) {
    if (!token) throw new Error('Откройте ссылку из терминала с токеном оператора.');
    const options = {headers: {'Authorization': `Bearer ${token}`}, cache:'no-store'};
    if (body !== undefined) { options.method='POST'; options.headers['Content-Type']='application/json'; options.body=JSON.stringify(body); }
    const response = await fetch(path, options);
    if (!response.ok) {
      let message = `HTTP ${response.status}`;
      try { message = (await response.json()).error || message; } catch (_) {}
      throw new Error(message);
    }
    return response;
  }
  function updateButtons() {
    const active = ['running','cancelling'].includes(job.state);
    $('start').disabled = pending || active || !capabilities?.blender_available;
    $('cancel').disabled = pending || job.state !== 'running' || !capabilities?.cancel;
    $('device').disabled = $('engine').value === 'eevee';
    $('denoise').disabled = $('engine').value === 'eevee';
  }
  function clearPreviews() {
    previewURLs.forEach(URL.revokeObjectURL); previewURLs=[];
    $('previews').replaceChildren(); lastResult=null;
  }
  async function makePreviews(state) {
    if (lastResult === state.id) return;
    clearPreviews(); lastResult = state.id;
    for (const [engine, run] of Object.entries(state.summary.runs)) {
      const response = await api(`/api/job/${state.id}/preview/${engine}`);
      if (job.id !== state.id || job.state !== 'rendered') return;
      const src = URL.createObjectURL(await response.blob());
      if (job.id !== state.id || job.state !== 'rendered') { URL.revokeObjectURL(src); return; }
      previewURLs.push(src);
      const card = document.createElement('article'); card.className='preview';
      const title = document.createElement('h3'); title.textContent=engine==='cycles'?'Cycles':'Eevee';
      const img = document.createElement('img'); img.src=src; img.alt=`Синтетический рендер ${title.textContent}`;
      const note = document.createElement('small'); note.textContent=`${run.size} × ${run.size} px · ${run.source_faces.toLocaleString('ru-RU')} граней · ${run.render_seconds.toFixed(2)} с`;
      const link = document.createElement('a'); link.href=src; link.download=`rustmap-${engine}.png`; link.textContent='Скачать PNG';
      card.append(title,img,note,link); $('previews').append(card);
    }
  }
  let polling = false, generation = 0;
  async function poll() {
    if (polling || pending) return;
    polling=true;
    const requestGeneration = generation;
    try {
      const next = await (await api('/api/job')).json();
      if (requestGeneration !== generation || pending) return;
      job=next; $('status').textContent=labels[job.state] || job.state;
      if (job.state === 'rendered') {
        $('status').textContent += job.summary.cache_status==='cache-hit'?' · локальный кэш':' · новый результат';
        $('meta').textContent=`GLB: ${job.summary.source_sha256}\nРельеф: ${job.summary.terrain || 'не указан'} · ${job.summary.grounding || 'не указано'}\n` + JSON.stringify(job.summary.runs,null,2);
        await makePreviews(job);
      } else {
        if (lastResult) clearPreviews();
        $('meta').textContent=job.summary?.message || '';
      }
      updateButtons();
    } catch (error) { $('error').textContent=error.message; if(job.state==='rendered') { clearPreviews(); } }
    finally { polling=false; }
  }
  $('engine').addEventListener('change', updateButtons);
  $('job-form').addEventListener('submit', async event => {
    event.preventDefault(); if (pending) return; pending=true; generation++; $('error').textContent=''; updateButtons();
    try {
      const value = {project:$('project').value.trim() || null,z:Number($('z').value),x:Number($('x').value),y:Number($('y').value),
        layers:$('layers').value.split(',').map(v=>v.trim()).filter(Boolean),dem:$('dem').value.trim(),engine:$('engine').value,
        device:$('engine').value==='eevee'?'cpu':$('device').value,denoise:$('engine').value!=='eevee' && $('denoise').checked,size:Number($('size').value),samples:Number($('samples').value),
        view:$('view').value,fresh:$('fresh').checked};
      job=await (await api('/api/job', value)).json(); clearPreviews(); $('status').textContent=labels.running; $('meta').textContent='';
    } catch (error) { $('error').textContent=error.message; }
    finally { pending=false; updateButtons(); await poll(); }
  });
  $('cancel').addEventListener('click', async () => {
    if (pending || job.state!=='running') return; pending=true; generation++; updateButtons();
    try { await api('/api/job/cancel', {id:job.id}); job.state='cancelling'; }
    catch (error) { $('error').textContent=error.message; }
    finally { pending=false; updateButtons(); await poll(); }
  });
  async function initialize() {
    try {
      capabilities=await (await api('/api/capabilities')).json();
      $('capability').textContent=`RustMap localhost:${capabilities.rustmap_port} · Blender ${capabilities.blender_available?'найден':'не найден'} · аппаратный GPU не проверен · ${capabilities.cancel?'отмена доступна':'отмена недоступна на этой ОС'}`;
      updateButtons(); await poll(); setInterval(poll, 1200);
    } catch (error) { $('error').textContent=error.message; $('status').textContent='Панель не авторизована'; }
  }
  initialize();
})();
