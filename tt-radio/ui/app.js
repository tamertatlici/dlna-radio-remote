(() => {
  'use strict';

  const $ = (s, el = document) => el.querySelector(s);
  const h = (tag, cls, text) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  };
  const icon = (name) => {
    const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    s.setAttribute('aria-hidden', 'true');
    const u = document.createElementNS('http://www.w3.org/2000/svg', 'use');
    u.setAttribute('href', '#i-' + name);
    s.appendChild(u);
    return s;
  };
  const store = {
    get(k, d) { try { const v = localStorage.getItem('radio.' + k); return v == null ? d : JSON.parse(v); } catch (_) { return d; } },
    set(k, v) { try { localStorage.setItem('radio.' + k, JSON.stringify(v)); } catch (_) { /* private mode */ } }
  };
  const tauri = window.__TAURI__ && window.__TAURI__.core;
  const tauriInvoke = tauri ? (cmd, args) => tauri.invoke(cmd, args) : null;
  // In a browser the page may be served by radio-server on a home computer, which
  // offers the same receiver commands over HTTP (checked with api/ping at start).
  const httpInvoke = async (cmd, args) => {
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), cmd === 'play_on_device' || cmd === 'discover_devices' ? 45000 : 15000);
    try {
      const r = await fetch('api/' + cmd, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(args || {}), signal: ctrl.signal });
      let j = {};
      try { j = await r.json(); } catch (_) { /* not JSON */ }
      if (!r.ok) throw (j.error || 'HTTP ' + r.status);
      return j.result;
    } catch (e) {
      if (e && e.name === 'AbortError') throw t('deviceSlow');
      throw e;
    } finally {
      clearTimeout(timer);
    }
  };
  let invoke = tauriInvoke;

  const T = {
    en: {
      favorites: 'Favorites', explore: 'Explore', search: 'Search', thisPhone: 'This phone',
      ready: 'Tap play to listen', connecting: 'Connecting…', live: 'Live', liveOn: 'Live on {d}',
      paused: 'Paused', stopped: 'Stopped', reconnecting: 'Reconnecting…',
      cantPlay: 'This station won’t play right now. Try another station.',
      sleep: 'Sleep timer', sleepIn: 'Stops in {m} min', sleepOff: 'Turn off timer', sleepTitle: 'Stop playing after',
      minutes: '{m} min', addFav: 'Add to favorites', inFav: 'In favorites',
      addedFav: 'Added to favorites', removedFav: 'Removed from favorites', edit: 'Edit', done: 'Done',
      noFavs: 'No favorites yet. Find a station in Explore or Search and tap the star.',
      addByLink: 'Add a station by link', name: 'Station name', streamLink: 'Stream link',
      logoLink: 'Logo link (optional)', add: 'Add station', added: 'Station added',
      needLink: 'Enter a stream link that starts with http:// or https://', needName: 'Enter a station name',
      searchPh: 'Station, genre or city', anyCountry: 'Any country', go: 'Search',
      searchHint: 'Search the free Radio Browser directory of stations worldwide. Tap a station to play it, or the star to keep it.',
      searching: 'Searching…', noResults: 'No stations found. Try a shorter name or another country.',
      searchFailed: 'Search is unavailable. Check your internet connection and try again.',
      playOn: 'Play on', findDevices: 'Find receivers again', finding: 'Looking for receivers on your Wi-Fi…',
      noDevices: 'No receivers found. Make sure the receiver is on and on the same Wi-Fi, or add it by IP address.',
      addByIp: 'Add by IP address', ipPh: 'For example 192.168.1.50', addDevice: 'Add',
      appOnly: 'Playing on receivers and speakers works in the Radio app. In the browser, sound plays on this device.',
      deviceError: '{d} didn’t respond. Check that it’s on and on the same Wi-Fi.',
      deviceSlow: 'The receiver is taking too long to answer. Try again in a moment.',
      ampAway: 'Can’t reach {d}; it may be off. Sound is now set to this phone: tap play.',
      homeApp: 'To play on your receiver at home, open the home version of the app on your Wi-Fi:',
      sound: 'Sound', soundTitle: 'Sound on the receiver', bass: 'Bass', mid: 'Mid', treble: 'Treble', apply: 'Apply',
      soundApplied: 'Sound applied', soundOff: 'Off', soundNote: 'Off gives the fastest station changes. The setting applies to everything played on the receiver from this app.',
      presetBass: 'Bass', presetVocal: 'Vocal', presetBright: 'Bright', presetLoud: 'Loudness',
      ampButtons: 'Buttons 1 to 9 on the receiver remote play your first nine favorites.', ampButtonsSaved: 'Receiver buttons updated',
      power: 'Power', volDown: 'Volume down', volUp: 'Volume up', remove: 'Remove {n}',
      prev: 'Previous station', next: 'Next station', play: 'Play', pause: 'Pause', stop: 'Stop',
      speaker: 'Speaker', receiver: 'Receiver', standby: 'Standby', muted: 'Muted', volume: 'Volume',
      lang: 'Türkçe'
    },
    tr: {
      favorites: 'Favoriler', explore: 'Keşfet', search: 'Ara', thisPhone: 'Bu telefon',
      ready: 'Dinlemek için oynat’a dokunun', connecting: 'Bağlanıyor…', live: 'Canlı', liveOn: '{d} üzerinde canlı',
      paused: 'Duraklatıldı', stopped: 'Durduruldu', reconnecting: 'Yeniden bağlanıyor…',
      cantPlay: 'Bu istasyon şu an çalmıyor. Başka bir istasyon deneyin.',
      sleep: 'Uyku zamanlayıcı', sleepIn: '{m} dk sonra durur', sleepOff: 'Zamanlayıcıyı kapat', sleepTitle: 'Şu süre sonra dur',
      minutes: '{m} dk', addFav: 'Favorilere ekle', inFav: 'Favorilerde',
      addedFav: 'Favorilere eklendi', removedFav: 'Favorilerden çıkarıldı', edit: 'Düzenle', done: 'Bitti',
      noFavs: 'Henüz favori yok. Keşfet veya Ara’dan bir istasyon bulup yıldıza dokunun.',
      addByLink: 'Bağlantıyla istasyon ekle', name: 'İstasyon adı', streamLink: 'Yayın bağlantısı',
      logoLink: 'Logo bağlantısı (isteğe bağlı)', add: 'İstasyonu ekle', added: 'İstasyon eklendi',
      needLink: 'http:// veya https:// ile başlayan bir yayın bağlantısı girin', needName: 'Bir istasyon adı girin',
      searchPh: 'İstasyon, tür veya şehir', anyCountry: 'Tüm ülkeler', go: 'Ara',
      searchHint: 'Dünyanın dört bir yanındaki istasyonları ücretsiz Radio Browser dizininde arayın. Çalmak için istasyona, saklamak için yıldıza dokunun.',
      searching: 'Aranıyor…', noResults: 'İstasyon bulunamadı. Daha kısa bir ad veya başka bir ülke deneyin.',
      searchFailed: 'Arama yapılamıyor. İnternet bağlantınızı kontrol edip tekrar deneyin.',
      playOn: 'Şurada çal', findDevices: 'Alıcıları yeniden ara', finding: 'Wi-Fi ağınızda alıcılar aranıyor…',
      noDevices: 'Alıcı bulunamadı. Alıcının açık ve aynı Wi-Fi ağında olduğundan emin olun veya IP adresiyle ekleyin.',
      addByIp: 'IP adresiyle ekle', ipPh: 'Örneğin 192.168.1.50', addDevice: 'Ekle',
      appOnly: 'Alıcı ve hoparlörlerde çalma Radio uygulamasında çalışır. Tarayıcıda ses bu cihazdan çalar.',
      deviceError: '{d} yanıt vermedi. Açık ve aynı Wi-Fi ağında olduğunu kontrol edin.',
      deviceSlow: 'Alıcı yanıt vermekte gecikiyor. Biraz sonra tekrar deneyin.',
      ampAway: '{d} yanıt vermiyor, kapalı olabilir. Ses bu telefona alındı; oynat’a dokunun.',
      homeApp: 'Evde amfide çalmak için ev Wi-Fi’ındayken uygulamanın ev sürümünü açın:',
      sound: 'Ses ayarı', soundTitle: 'Amfideki ses ayarı', bass: 'Bas', mid: 'Orta', treble: 'Tiz', apply: 'Uygula',
      soundApplied: 'Ses ayarı uygulandı', soundOff: 'Kapalı', soundNote: 'Kapalıyken istasyonlar en hızlı açılır. Ayar, bu uygulamadan amfide çalınan her şey için geçerlidir.',
      presetBass: 'Bas', presetVocal: 'Vokal', presetBright: 'Parlak', presetLoud: 'Loudness',
      ampButtons: 'Amfi kumandasındaki 1-9 tuşları ilk dokuz favorinizi çalar.', ampButtonsSaved: 'Amfi tuşları güncellendi',
      power: 'Güç', volDown: 'Sesi azalt', volUp: 'Sesi artır', remove: '{n} istasyonunu kaldır',
      prev: 'Önceki istasyon', next: 'Sonraki istasyon', play: 'Oynat', pause: 'Duraklat', stop: 'Durdur',
      speaker: 'Hoparlör', receiver: 'Alıcı', standby: 'Bekleme modunda', muted: 'Sessiz', volume: 'Ses',
      lang: 'English'
    }
  };

  const CAT = window.RADIO_CATALOGUE;
  const builtIn = new Map(CAT.stations.map((s) => [s.id, s]));
  const temp = new Map();
  let custom = store.get('custom', []);
  const station = (id) => builtIn.get(id) || custom.find((s) => s.id === id) || temp.get(id);

  const S = {
    lang: store.get('lang', 'en'),
    favs: (store.get('favorites', null) || CAT.favorites.slice()).filter((id) => station(id)),
    current: null,
    tab: store.get('tab', 'favorites'),
    want: false,
    playing: false,
    output: store.get('output', null),
    devices: [],
    editing: false,
    sleepEnd: 0,
    track: '',
    retries: 0,
    hls: null,
    dialLock: false,
    results: null,
    query: store.get('query', { q: '', cc: '' })
  };
  S.current = station(store.get('current', '')) ? store.get('current', '') : (S.favs[0] || CAT.stations[0].id);

  const t = (k, vars) => {
    let s = (T[S.lang] && T[S.lang][k]) || T.en[k] || k;
    if (vars) for (const [a, b] of Object.entries(vars)) s = s.replace('{' + a + '}', b);
    return s;
  };
  const audio = $('#audio');
  const isHls = (u) => /\.m3u8(\?|$)/i.test(u);
  const regionName = (() => {
    let dn = null;
    return (cc) => {
      if (!cc) return '';
      try { dn = dn && dn.lang === S.lang ? dn : Object.assign(new Intl.DisplayNames([S.lang], { type: 'region' }), { lang: S.lang }); return dn.of(cc.toUpperCase()) || cc; } catch (_) { return cc; }
    };
  })();
  const initials = (name) => {
    const words = String(name).replace(/[^\p{L}\p{N}. ]/gu, ' ').split(/\s+/).filter(Boolean);
    // "KISS 92.5" reads better as K925 than K9.
    if (words.length > 1 && /^\d/.test(words[1])) return (words[0][0] + words[1].replace(/\D/g, '').slice(0, 3)).toUpperCase();
    return (words.slice(0, 2).map((w) => w[0]).join('') || '?').toUpperCase();
  };
  const dialIds = () => (S.favs.length ? S.favs : CAT.stations.map((s) => s.id));

  // ---------- small UI helpers ----------
  let toastTimer = 0;
  function toast(msg) {
    const el = $('#toast');
    el.textContent = msg;
    el.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { el.hidden = true; }, 2600);
  }
  function setStatus(msg, kind) {
    const el = $('#now-status');
    el.textContent = msg;
    el.className = 'status' + (kind ? ' ' + kind : '');
    renderMini();
  }
  function fillLogo(el, st) {
    el.textContent = '';
    el.classList.remove('mono');
    const mono = () => { el.textContent = ''; el.classList.add('mono'); el.textContent = initials(st.name); };
    if (!st.logo) return mono();
    const img = new Image();
    img.alt = '';
    img.decoding = 'async';
    img.loading = 'lazy';
    img.referrerPolicy = 'no-referrer';
    img.onerror = mono;
    img.src = st.logo;
    el.appendChild(img);
  }
  function logo(st, cls) {
    const el = h('div', 'logo' + (cls ? ' ' + cls : ''));
    fillLogo(el, st);
    return el;
  }

  // ---------- sheet ----------
  function openSheet(build) {
    const sheet = $('#sheet');
    sheet.textContent = '';
    sheet.appendChild(h('div', 'grab'));
    build(sheet);
    $('#backdrop').hidden = false;
    sheet.hidden = false;
    const f = sheet.querySelector('input, button:not(.grab)');
    if (f && f.tagName === 'INPUT') setTimeout(() => f.focus(), 60);
  }
  function closeSheet() {
    $('#sheet').hidden = true;
    $('#backdrop').hidden = true;
  }
  $('#backdrop').addEventListener('click', closeSheet);
  document.addEventListener('keydown', (e) => { if (e.key === 'Escape') closeSheet(); });

  // ---------- now playing ----------
  function renderNow() {
    const st = station(S.current);
    $('#now-name').textContent = st.name;
    fillLogo($('#now-logo'), st);
    document.title = st.name + ' | Radio';
    const fav = S.favs.includes(st.id);
    const favBtn = $('#fav');
    favBtn.classList.toggle('on', fav);
    $('#fav-icon').firstChild.setAttribute('href', fav ? '#i-star-on' : '#i-star');
    $('#fav-label').textContent = fav ? t('inFav') : t('addFav');
    const busy = S.want && !S.playing;
    $('#play').classList.toggle('loading', busy);
    $('#play-icon').firstChild.setAttribute('href', S.want ? (S.output ? '#i-stop' : '#i-pause') : '#i-play');
    $('#play').setAttribute('aria-label', S.want ? (S.output ? t('stop') : t('pause')) : t('play'));
    $('#dial').classList.toggle('playing', S.playing);
    document.querySelectorAll('.tick').forEach((b) => b.classList.toggle('current', b.dataset.id === S.current));
    document.querySelectorAll('.tile').forEach((b) => {
      const cur = b.dataset.id === S.current;
      b.classList.toggle('current', cur);
      const bars = b.querySelector('.bars');
      if (cur && S.playing && !bars) {
        const g = h('span', 'bars');
        g.append(h('i'), h('i'), h('i'));
        b.appendChild(g);
      } else if ((!cur || !S.playing) && bars) bars.remove();
    });
    updateMediaSession(st);
    renderMini();
  }

  function renderOutput() {
    if (typeof renderEqButton === 'function') renderEqButton();
    const btn = $('#output');
    btn.classList.toggle('remote', !!S.output);
    btn.querySelector('use').setAttribute('href', S.output ? '#i-receiver' : '#i-phone');
    $('#output-name').textContent = S.output ? S.output.name : t('thisPhone');
    renderVolume();
  }

  let devStatus = null;
  function renderVolume() {
    const box = $('#volume');
    box.textContent = '';
    if (!S.output || !S.output.control) return;
    const minus = h('button', 'round');
    minus.type = 'button';
    minus.setAttribute('aria-label', t('volDown'));
    minus.appendChild(icon('minus'));
    minus.onclick = () => stepVolume(false);
    const level = h('span', 'level', levelText());
    const plus = h('button', 'round');
    plus.type = 'button';
    plus.setAttribute('aria-label', t('volUp'));
    plus.appendChild(icon('plus'));
    plus.onclick = () => stepVolume(true);
    const pw = h('button', 'round power' + (devStatus && devStatus.power ? ' on' : ''));
    pw.type = 'button';
    pw.setAttribute('aria-label', t('power'));
    pw.appendChild(icon('power'));
    pw.onclick = togglePower;
    box.append(minus, level, plus, pw);
  }
  function levelText() {
    if (!devStatus) return t('volume');
    if (!devStatus.power) return t('standby');
    if (devStatus.mute) return t('muted');
    const v = devStatus.volume;
    if (v == null) return t('volume');
    return devStatus.volume_unit === 'dB' ? `${Number(v).toFixed(1)} dB` : String(v);
  }

  // ---------- dial ----------
  function renderDial() {
    const track = $('#dial-track');
    track.textContent = '';
    for (const id of dialIds()) {
      const st = station(id);
      if (!st) continue;
      const b = h('button', 'tick');
      b.type = 'button';
      b.dataset.id = id;
      b.appendChild(h('span', null, st.name));
      b.onclick = () => tune(id, { scroll: true, play: true });
      track.appendChild(b);
    }
    scrollDial(false);
  }
  function scrollDial(smooth) {
    const track = $('#dial-track');
    const i = dialIds().indexOf(S.current);
    if (i < 0) return;
    S.dialLock = true;
    track.scrollTo({ left: i * 88, behavior: smooth ? 'smooth' : 'auto' });
    clearTimeout(scrollDial.t);
    scrollDial.t = setTimeout(() => { S.dialLock = false; }, smooth ? 600 : 80);
  }
  let dialTimer = 0;
  $('#dial-track').addEventListener('scroll', () => {
    if (S.dialLock) return;
    clearTimeout(dialTimer);
    dialTimer = setTimeout(() => {
      const ids = dialIds();
      const i = Math.max(0, Math.min(ids.length - 1, Math.round($('#dial-track').scrollLeft / 88)));
      if (ids[i] && ids[i] !== S.current) tune(ids[i], { scroll: false, play: S.want });
    }, 160);
  }, { passive: true });

  function tune(id, opts) {
    if (!station(id)) return;
    const changed = id !== S.current;
    S.current = id;
    store.set('current', id);
    renderNow();
    if (opts.scroll) scrollDial(true);
    if (opts.play && (changed || !S.want)) start();
  }
  function step(dir) {
    const ids = dialIds();
    let i = ids.indexOf(S.current);
    i = i < 0 ? 0 : (i + dir + ids.length) % ids.length;
    tune(ids[i], { scroll: true, play: S.want });
  }

  // ---------- playback ----------
  let startTimer = 0;
  let playToken = 0;
  const nativeFailed = new Set();
  const nativeHlsFirst = () => !!audio.canPlayType('application/vnd.apple.mpegurl') &&
    (/Apple/.test(navigator.vendor || '') || !('MediaSource' in window || 'ManagedMediaSource' in window));

  function detachHls() {
    if (S.hls) { try { S.hls.destroy(); } catch (_) { /* ignore */ } S.hls = null; }
  }
  function loadHls() {
    if (window.Hls) return Promise.resolve();
    if (loadHls.p) return loadHls.p;
    loadHls.p = new Promise((resolve) => {
      const s = document.createElement('script');
      s.src = 'hls.light.min.js';
      s.onload = resolve;
      s.onerror = resolve;
      document.head.appendChild(s);
    });
    return loadHls.p;
  }

  async function start() {
    const st = station(S.current);
    const token = ++playToken;
    S.want = true;
    S.playing = false;
    clearTimeout(trackTimer);
    setTrack('');
    renderNow();
    setStatus(t('connecting'));
    if (S.output) return startRemote();
    clearTimeout(startTimer);
    startTimer = setTimeout(() => { if (token === playToken && S.want && !S.playing) fail(token, 'timeout'); }, 20000);
    try {
      detachHls();
      let src = st.url;
      if (tauriInvoke) {
        try { src = await tauriInvoke('phone_stream_url', { url: st.url }); } catch (_) { src = st.url; }
      } else if (isHls(st.url) && !(nativeHlsFirst() && !nativeFailed.has(st.id))) {
        // Safari plays HLS natively and reliably. Elsewhere hls.js is safer: Chrome's
        // newer built-in HLS cannot play packed-AAC streams such as Kral Pop or KISS.
        await loadHls();
        if (window.Hls && window.Hls.isSupported()) {
          const hls = new window.Hls({ enableWorker: true, lowLatencyMode: false });
          S.hls = hls;
          hls.on(window.Hls.Events.ERROR, (_e, d) => { if (d && d.fatal && token === playToken) fail(token, 'hls ' + d.type + ' ' + d.details); });
          hls.loadSource(st.url);
          hls.attachMedia(audio);
          await audio.play();
          return;
        }
      }
      if (token !== playToken) return;
      audio.src = src;
      await audio.play();
    } catch (e) {
      if (token !== playToken) return;
      if (e && e.name === 'NotAllowedError') {
        S.want = false;
        renderNow();
        setStatus(t('ready'));
        return;
      }
      fail(token, 'play() ' + (e && e.name) + ' ' + (e && e.message));
    }
  }

  function fail(token, reason) {
    if (token !== playToken || !S.want) return;
    const cur = station(S.current);
    console.warn('[radio] playback problem:', reason, cur.url);
    if (!S.hls && !tauriInvoke && isHls(cur.url)) nativeFailed.add(cur.id);
    S.playing = false;
    if (!S.output && S.retries < 3) {
      S.retries += 1;
      setStatus(t('reconnecting'));
      renderNow();
      setTimeout(() => { if (token === playToken && S.want) start(); }, 1200 * S.retries);
      return;
    }
    S.retries = 0;
    S.want = false;
    clearTimeout(startTimer);
    stopPhone();
    renderNow();
    setStatus(t('cantPlay'), 'error');
  }

  function stopPhone() {
    detachHls();
    audio.pause();
    audio.removeAttribute('src');
    try { audio.load(); } catch (_) { /* ignore */ }
  }

  function pause() {
    playToken++;
    S.want = false;
    S.playing = false;
    S.retries = 0;
    clearTimeout(startTimer);
    clearTimeout(trackTimer);
    setTrack('');
    if (S.output) {
      const d = S.output;
      invoke('stop_device', { ip: d.ip }).catch(() => {});
      setStatus(t('stopped'));
    } else {
      stopPhone();
      setStatus(t('paused'));
    }
    renderNow();
  }

  audio.addEventListener('playing', () => {
    if (!S.want || S.output) return;
    S.playing = true;
    S.retries = 0;
    clearTimeout(startTimer);
    setStatus(t('live'), 'live');
    renderNow();
    setTimeout(pollTrack, 1500);
  });
  audio.addEventListener('waiting', () => { if (S.want && !S.output) setStatus(t('connecting')); });
  audio.addEventListener('error', () => { if (S.want && !S.output && !S.hls && audio.getAttribute('src')) fail(playToken, 'media ' + (audio.error ? audio.error.code + ' ' + audio.error.message : '')); });
  audio.addEventListener('ended', () => { if (S.want && !S.output) fail(playToken, 'ended'); });
  audio.addEventListener('pause', () => {
    if (S.want && !S.output && S.playing) { S.want = false; S.playing = false; setStatus(t('paused')); renderNow(); }
  });

  // One receiver request at a time. Taps that arrive meanwhile are merged: when the
  // running request finishes, the newest station is sent once.
  let remoteBusy = false;
  async function startRemote() {
    if (remoteBusy) return;
    remoteBusy = true;
    const d = S.output;
    try {
      for (;;) {
        const sentFor = playToken;
        const cur = station(S.current);
        let err = null;
        try {
          await invoke('play_on_device', { ip: d.ip, url: cur.url, title: cur.name, logo: cur.logo || null, direct: false });
        } catch (e) {
          err = e;
        }
        if (sentFor !== playToken) {
          if (S.want && S.output === d) continue; // a newer station was chosen meanwhile
          return;
        }
        if (err) {
          S.want = false;
          S.playing = false;
          const msg = String(err || '');
          // Receiver switched off (no network in standby) or not reachable: say so in plain
          // words and move the output to this phone, so one tap on play continues here.
          if (/no route|unreachable|timed out|refused|connect|did.?n.t respond|no answer|taking too long|Failed to fetch|Load failed|NetworkError|no receiver|answered/i.test(msg)) {
            S.output = null;
            store.set('output', null);
            renderOutput();
            renderNow();
            setStatus(t('ampAway', { d: d.name }), 'error');
            return;
          }
          renderNow();
          setStatus(msg && msg.length < 160 ? msg : t('deviceError', { d: d.name }), 'error');
          return;
        }
        S.playing = true;
        setStatus(t('liveOn', { d: d.name }), 'live');
        renderNow();
        refreshDevice();
        setTimeout(pollTrack, 4000);
        return;
      }
    } finally {
      remoteBusy = false;
    }
  }

  async function refreshDevice() {
    if (!S.output || !S.output.control) return;
    if (invoke === httpInvoke) {
      // Left home (no home server): play on the phone instead.
      const ok = await fetch('api/ping', { cache: 'no-store' }).then((r) => r.ok).catch(() => false);
      if (!ok) { S.output = null; renderOutput(); renderNow(); return; }
    }
    const ip = S.output.ip;
    try {
      const s = await invoke('device_status', { ip });
      if (S.output && S.output.ip === ip) { devStatus = s; renderVolume(); }
    } catch (_) {
      devStatus = null;
      renderVolume();
    }
  }
  let volTimer = 0;
  async function stepVolume(up) {
    if (!S.output) return;
    try { await invoke('device_volume', { ip: S.output.ip, up }); } catch (e) { toast(String(e)); }
    clearTimeout(volTimer);
    volTimer = setTimeout(refreshDevice, 350);
  }
  async function togglePower() {
    if (!S.output) return;
    const on = !(devStatus && devStatus.power);
    try { await invoke('device_power', { ip: S.output.ip, on }); } catch (e) { toast(String(e)); }
    setTimeout(refreshDevice, on ? 3000 : 800);
  }

  // ---------- now playing (app only: the Rust relay reads ICY and HLS titles) ----------
  const norm = (x) => String(x || '').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '');
  // Turkish Shoutcast servers often send Latin-5 text that arrives as Latin-1.
  const LATIN5 = { 'Ð': 'Ğ', 'Ý': 'İ', 'Þ': 'Ş', 'ð': 'ğ', 'ý': 'ı', 'þ': 'ş' };
  function usefulTitle(title, st) {
    let t = String(title || '').trim();
    if (st.country === 'TR') t = t.replace(/[ÐÝÞðýþ]/g, (c) => LATIN5[c]);
    if (!t || /^\d+\s*-\s*\d+$/.test(t) || /nrjaudio_/i.test(t)) return '';
    const n = norm(t);
    const s = norm(st.name);
    if (!n || (s && (n.includes(s) || s.includes(n)))) return '';
    return t;
  }
  let trackTimer = 0;
  function setTrack(text) {
    const el = $('#now-track');
    el.textContent = text;
    el.hidden = !text;
    if (S.track !== text) {
      S.track = text;
      updateMediaSession(station(S.current));
    }
    renderMini();
  }
  let pollGen = 0;
  async function pollTrack() {
    clearTimeout(trackTimer);
    const gen = ++pollGen;
    if (!invoke || !S.want) { setTrack(''); return; }
    const st = station(S.current);
    let title = '';
    try { title = await invoke('now_playing', { url: st.url }); } catch (_) { return; /* app without this command */ }
    if (gen !== pollGen || st.id !== S.current || !S.want) return;
    setTrack(usefulTitle(title, st));
    trackTimer = setTimeout(pollTrack, 8000);
  }

  // ---------- media session ----------
  function updateMediaSession(st) {
    if (!('mediaSession' in navigator)) return;
    try {
      navigator.mediaSession.metadata = new MediaMetadata({
        title: S.track || st.name,
        artist: S.track ? st.name : 'Radio',
        artwork: st.logo ? [{ src: st.logo, sizes: '512x512' }] : []
      });
      navigator.mediaSession.playbackState = S.playing ? 'playing' : 'paused';
    } catch (_) { /* older browsers */ }
  }
  if ('mediaSession' in navigator) {
    const set = (a, fn) => { try { navigator.mediaSession.setActionHandler(a, fn); } catch (_) { /* unsupported */ } };
    set('play', () => start());
    set('pause', () => pause());
    set('stop', () => pause());
    set('previoustrack', () => step(-1));
    set('nexttrack', () => step(1));
  }

  // ---------- sleep timer ----------
  let sleepTick = 0;
  function renderSleep() {
    const left = S.sleepEnd ? Math.max(0, Math.ceil((S.sleepEnd - Date.now()) / 60000)) : 0;
    $('#sleep').classList.toggle('on', !!S.sleepEnd);
    $('#sleep-label').textContent = S.sleepEnd ? t('sleepIn', { m: left }) : t('sleep');
  }
  function setSleep(min) {
    clearInterval(sleepTick);
    S.sleepEnd = min ? Date.now() + min * 60000 : 0;
    if (min) {
      sleepTick = setInterval(() => {
        if (Date.now() >= S.sleepEnd) {
          clearInterval(sleepTick);
          S.sleepEnd = 0;
          if (S.want) pause();
        }
        renderSleep();
      }, 15000);
    }
    renderSleep();
  }
  $('#sleep').onclick = () => openSheet((sh) => {
    sh.appendChild(h('h3', null, t('sleepTitle')));
    const opts = h('div', 'options');
    for (const m of [15, 30, 45, 60, 90, 120]) {
      const b = h('button', null, t('minutes', { m }));
      b.type = 'button';
      b.onclick = () => { setSleep(m); closeSheet(); };
      opts.appendChild(b);
    }
    sh.appendChild(opts);
    if (S.sleepEnd) {
      const off = h('button', 'btn secondary', t('sleepOff'));
      off.type = 'button';
      off.style.marginTop = '12px';
      off.style.width = '100%';
      off.onclick = () => { setSleep(0); closeSheet(); };
      sh.appendChild(off);
    }
  });

  // ---------- favorites ----------
  // Receiver preset buttons 1-9 follow the first nine favorites (home server only).
  S.presetUrls = [];
  const homeServer = () => invoke && invoke === httpInvoke;
  async function loadPresets() {
    try { S.presetUrls = (await invoke('get_presets')).map((p) => p.url); } catch (_) { S.presetUrls = []; }
    if (S.tab === 'favorites') renderPanel();
  }
  async function pushPresets(announce) {
    if (!homeServer()) return;
    const stations = S.favs.slice(0, 9).map(station).filter(Boolean).map((st) => ({ name: st.name, url: st.url, logo: st.logo || null }));
    try {
      const saved = await invoke('set_presets', { stations });
      S.presetUrls = saved.map((p) => p.url);
      if (announce) toast(t('ampButtonsSaved'));
      if (S.tab === 'favorites') renderPanel();
    } catch (_) { /* keep the old buttons */ }
  }
  function saveFavs() {
    store.set('favorites', S.favs);
    // Only a change to the first nine favorites changes the receiver buttons.
    const first9 = S.favs.slice(0, 9).join();
    if (homeServer() && first9 !== store.get('lastPushed', '')) {
      store.set('lastPushed', first9);
      pushPresets(true);
    }
  }
  function keepStation(st) {
    if (builtIn.has(st.id) || custom.some((c) => c.id === st.id)) return;
    custom.push({ id: st.id, name: st.name, url: st.url, logo: st.logo || null, country: st.country || '', codec: st.codec || '' });
    store.set('custom', custom);
  }
  function toggleFav(id) {
    const st = station(id);
    if (!st) return;
    if (S.favs.includes(id)) {
      S.favs = S.favs.filter((x) => x !== id);
      toast(t('removedFav'));
    } else {
      keepStation(st);
      S.favs.push(id);
      toast(t('addedFav'));
    }
    saveFavs();
    renderDial();
    renderNow();
    renderPanel();
  }
  $('#fav').onclick = () => toggleFav(S.current);

  // ---------- panels ----------
  function tile(st, removable) {
    const b = h('button', 'tile');
    b.type = 'button';
    b.dataset.id = st.id;
    b.appendChild(logo(st));
    b.appendChild(h('span', 'name', st.name));
    const slot = S.presetUrls.indexOf(st.url);
    if (slot >= 0) {
      const n = h('span', 'num', String(slot + 1));
      n.setAttribute('aria-label', 'Receiver button ' + (slot + 1));
      b.appendChild(n);
    }
    b.onclick = (e) => {
      if (e.target.closest('.remove')) return;
      tune(st.id, { scroll: true, play: true });
    };
    if (removable) {
      const r = h('span', 'remove');
      r.setAttribute('role', 'button');
      r.setAttribute('tabindex', '0');
      r.setAttribute('aria-label', t('remove', { n: st.name }));
      r.appendChild(icon('close'));
      r.onclick = (e) => { e.stopPropagation(); toggleFav(st.id); };
      b.appendChild(r);
    }
    return b;
  }
  function grid(ids, removable) {
    const g = h('div', 'grid');
    for (const id of ids) { const st = station(id); if (st) g.appendChild(tile(st, removable)); }
    return g;
  }

  function renderPanel() {
    const p = $('#panel');
    p.textContent = '';
    document.querySelectorAll('.tabs button').forEach((b) => {
      b.setAttribute('aria-selected', String(b.dataset.tab === S.tab));
      b.textContent = t(b.dataset.tab);
    });
    if (S.tab === 'favorites') renderFavorites(p);
    else if (S.tab === 'explore') renderExplore(p);
    else renderSearch(p);
    renderNow();
  }

  function renderFavorites(p) {
    const head = h('h2', null, t('favorites'));
    if (S.favs.length) {
      const e = h('button', 'chip ghost', S.editing ? t('done') : t('edit'));
      e.type = 'button';
      e.onclick = () => { S.editing = !S.editing; renderPanel(); };
      head.appendChild(e);
    }
    p.appendChild(head);
    if (!S.favs.length) { p.appendChild(h('p', 'empty', t('noFavs'))); return; }
    if (S.presetUrls.length) p.appendChild(h('p', 'note', t('ampButtons')));
    p.appendChild(grid(S.favs, S.editing));
  }

  function renderExplore(p) {
    for (const c of CAT.collections) {
      p.appendChild(h('h2', null, c.name[S.lang] || c.name.en));
      p.appendChild(grid(c.ids, false));
    }
    const mine = custom.filter((s) => !s.id.startsWith('rb-'));
    if (mine.length) {
      p.appendChild(h('h2', null, S.lang === 'tr' ? 'Eklediğiniz istasyonlar' : 'Stations you added'));
      p.appendChild(grid(mine.map((s) => s.id), false));
    }
    const add = h('button', 'btn secondary', t('addByLink'));
    add.type = 'button';
    add.style.marginTop = '22px';
    add.style.width = '100%';
    add.onclick = openAddStation;
    p.appendChild(add);
  }

  function openAddStation() {
    openSheet((sh) => {
      sh.appendChild(h('h3', null, t('addByLink')));
      const form = h('form', 'stack');
      const field = (label, type, ph) => {
        const l = h('label', null, label);
        const wrap = h('div', 'field');
        const i = h('input');
        i.type = type;
        i.autocomplete = 'off';
        i.autocapitalize = 'off';
        i.spellcheck = false;
        if (ph) i.placeholder = ph;
        wrap.appendChild(i);
        l.appendChild(wrap);
        form.appendChild(l);
        return i;
      };
      const name = field(t('name'), 'text');
      name.autocapitalize = 'words';
      const url = field(t('streamLink'), 'url', 'https://');
      const lg = field(t('logoLink'), 'url', 'https://');
      const err = h('p', 'note');
      const ok = h('button', 'btn', t('add'));
      ok.type = 'submit';
      form.append(err, ok);
      form.onsubmit = (e) => {
        e.preventDefault();
        const n = name.value.trim();
        const u = url.value.trim();
        if (!n) { err.textContent = t('needName'); name.focus(); return; }
        if (!/^https?:\/\/\S+$/i.test(u)) { err.textContent = t('needLink'); url.focus(); return; }
        const st = { id: 'c-' + Date.now().toString(36), name: n, url: u, logo: /^https:\/\//i.test(lg.value.trim()) ? lg.value.trim() : null };
        custom.push(st);
        store.set('custom', custom);
        S.favs.push(st.id);
        saveFavs();
        closeSheet();
        toast(t('added'));
        renderDial();
        tune(st.id, { scroll: true, play: true });
        renderPanel();
      };
      sh.appendChild(form);
    });
  }

  // ---------- search (Radio Browser) ----------
  const RB_HOSTS = ['de1.api.radio-browser.info', 'fi1.api.radio-browser.info', 'de2.api.radio-browser.info', 'nl1.api.radio-browser.info'];
  const COUNTRIES = ['TR', 'CA', 'US', 'GB', 'DE', 'FR', 'NL', 'IT', 'ES', 'AU', 'AZ', 'AE', 'BR', 'GR', 'JP', 'MX'];
  async function rbSearch(q, cc) {
    const params = new URLSearchParams({ hidebroken: 'true', order: 'clickcount', reverse: 'true', limit: '50' });
    if (q) params.set('name', q);
    if (cc) params.set('countrycode', cc);
    let lastErr = null;
    for (const host of RB_HOSTS) {
      try {
        const ctrl = new AbortController();
        const timer = setTimeout(() => ctrl.abort(), 8000);
        const r = await fetch(`https://${host}/json/stations/search?${params}`, { signal: ctrl.signal });
        clearTimeout(timer);
        if (!r.ok) throw new Error('HTTP ' + r.status);
        const list = await r.json();
        return list.map((x) => ({
          id: 'rb-' + x.stationuuid,
          name: String(x.name || '').trim() || 'Radio',
          url: x.url_resolved || x.url,
          logo: /^https:\/\//i.test(x.favicon || '') ? x.favicon : null,
          country: x.countrycode || '',
          codec: [x.codec, x.bitrate ? String(x.bitrate) : ''].filter(Boolean).join(' ')
        })).filter((s) => /^https?:\/\//i.test(s.url || ''));
      } catch (e) { lastErr = e; }
    }
    throw lastErr || new Error('search failed');
  }

  function renderSearch(p) {
    const form = h('form', 'searchbar');
    const field = h('div', 'field');
    field.appendChild(icon('search'));
    const input = h('input');
    input.type = 'search';
    input.enterKeyHint = 'search';
    input.placeholder = t('searchPh');
    input.value = S.query.q;
    input.setAttribute('aria-label', t('search'));
    field.appendChild(input);
    const sel = h('select', 'field');
    sel.setAttribute('aria-label', t('anyCountry'));
    sel.appendChild(new Option(t('anyCountry'), ''));
    for (const cc of COUNTRIES) sel.appendChild(new Option(regionName(cc), cc));
    sel.value = S.query.cc;
    form.append(field, sel);
    p.appendChild(form);
    const out = h('div');
    p.appendChild(out);

    const showResults = () => {
      out.textContent = '';
      if (S.results == null) { out.appendChild(h('p', 'note', t('searchHint'))); return; }
      if (S.results === 'loading') { out.appendChild(h('p', 'note', t('searching'))); return; }
      if (S.results === 'error') { out.appendChild(h('p', 'note', t('searchFailed'))); return; }
      if (!S.results.length) { out.appendChild(h('p', 'empty', t('noResults'))); return; }
      const list = h('div', 'list');
      for (const st of S.results) {
        temp.set(st.id, st);
        const row = h('div', 'row' + (st.id === S.current ? ' selected' : ''));
        row.dataset.id = st.id;
        row.appendChild(logo(st));
        const meta = h('div', 'meta');
        meta.appendChild(h('div', 'title', st.name));
        meta.appendChild(h('div', 'sub', [regionName(st.country), st.codec].filter(Boolean).join(', ')));
        row.appendChild(meta);
        row.setAttribute('role', 'button');
        row.tabIndex = 0;
        row.onclick = (e) => { if (!e.target.closest('.act')) { tune(st.id, { scroll: false, play: true }); showResults(); } };
        const fav = S.favs.includes(st.id);
        const star = h('button', 'act' + (fav ? ' on' : ''));
        star.type = 'button';
        star.setAttribute('aria-label', fav ? t('inFav') : t('addFav'));
        star.appendChild(icon(fav ? 'star-on' : 'star'));
        star.onclick = () => toggleFav(st.id);
        row.appendChild(star);
        list.appendChild(row);
      }
      out.appendChild(list);
    };

    const run = async () => {
      S.query = { q: input.value.trim(), cc: sel.value };
      store.set('query', S.query);
      if (!S.query.q && !S.query.cc) { S.results = null; showResults(); return; }
      S.results = 'loading';
      showResults();
      try { S.results = await rbSearch(S.query.q, S.query.cc); } catch (_) { S.results = 'error'; }
      if (S.tab === 'search') showResults();
    };
    form.onsubmit = (e) => { e.preventDefault(); input.blur(); run(); };
    sel.onchange = run;
    showResults();
  }

  document.querySelectorAll('.tabs button').forEach((b) => {
    b.onclick = () => { S.tab = b.dataset.tab; S.editing = false; store.set('tab', S.tab); renderPanel(); };
  });

  // ---------- output picker ----------
  function chooseOutput(d) {
    const wasPlaying = S.want;
    if (wasPlaying) pause();
    S.output = d;
    devStatus = null;
    store.set('output', d);
    renderOutput();
    renderNow();
    closeSheet();
    if (d) refreshDevice();
    if (wasPlaying) start();
    else setStatus(t('ready'));
  }

  function deviceRow(d, selected) {
    const row = h('button', 'row' + (selected ? ' selected' : ''));
    row.type = 'button';
    const ic = h('div', 'logo');
    ic.style.background = 'var(--panel-2)';
    ic.style.color = 'var(--ink)';
    ic.appendChild(icon(d ? 'receiver' : 'phone'));
    row.appendChild(ic);
    const meta = h('div', 'meta');
    meta.appendChild(h('div', 'title', d ? d.name : t('thisPhone')));
    if (d) meta.appendChild(h('div', 'sub', [[d.manufacturer, d.model].filter(Boolean).join(' '), d.ip].filter(Boolean).join(', ')));
    row.appendChild(meta);
    if (selected) row.appendChild(icon('check'));
    row.onclick = () => chooseOutput(d);
    return row;
  }

  function openOutput() {
    openSheet((sh) => {
      sh.appendChild(h('h3', null, t('playOn')));
      const list = h('div', 'list');
      sh.appendChild(list);
      const note = h('p', 'note');
      sh.appendChild(note);
      const draw = () => {
        list.textContent = '';
        list.appendChild(deviceRow(null, !S.output));
        for (const d of S.devices) list.appendChild(deviceRow(d, S.output && S.output.ip === d.ip));
        if (S.output && !S.devices.some((d) => d.ip === S.output.ip)) list.appendChild(deviceRow(S.output, true));
      };
      draw();
      if (!invoke) {
        note.textContent = t('homeApp') + ' ';
        const a = h('a', null, 'http://10.0.0.53:8091');
        a.href = 'http://10.0.0.53:8091/';
        note.appendChild(a);
        return;
      }
      const again = h('button', 'btn secondary', t('findDevices'));
      again.type = 'button';
      again.style.width = '100%';
      const find = async () => {
        note.textContent = t('finding');
        again.disabled = true;
        try {
          const list = await invoke('discover_devices');
          if (list && list.length) S.devices = list; // a scan that misses a busy receiver keeps the list
        } catch (_) { /* keep what we had */ }
        again.disabled = false;
        note.textContent = S.devices.length ? '' : t('noDevices');
        draw();
      };
      again.onclick = find;
      sh.appendChild(again);
      const form = h('form', 'searchbar');
      form.style.marginTop = '12px';
      const f = h('div', 'field');
      const ip = h('input');
      ip.inputMode = 'decimal';
      ip.placeholder = t('ipPh');
      ip.setAttribute('aria-label', t('addByIp'));
      f.appendChild(ip);
      const add = h('button', 'btn', t('addDevice'));
      add.type = 'submit';
      form.append(f, add);
      form.onsubmit = async (e) => {
        e.preventDefault();
        const v = ip.value.trim();
        if (!/^\d{1,3}(\.\d{1,3}){3}$/.test(v)) { ip.focus(); return; }
        note.textContent = t('finding');
        try {
          const d = await invoke('add_device', { ip: v });
          S.devices = S.devices.filter((x) => x.ip !== d.ip).concat(d);
          note.textContent = '';
          draw();
        } catch (err) { note.textContent = String(err); }
      };
      sh.appendChild(h('p', 'note', t('addByIp')));
      sh.appendChild(form);
      if (!S.devices.length) {
        // Devices this home computer already knows show at once; the scan refreshes them.
        invoke('known_devices').then((l) => { if (l && l.length && !S.devices.length) { S.devices = l; draw(); } }).catch(() => {});
        find();
      }
    });
  }
  $('#output').onclick = openOutput;

  // ---------- equalizer (receiver playback through the home server) ----------
  let eqState = null; // { eq: {bass, mid, treble}, available } once the server answered
  function renderEqButton() {
    const show = !!(S.output && eqState && eqState.available);
    $('#eq').hidden = !show;
    if (!show) return;
    const e = eqState.eq;
    const flat = !e.bass && !e.mid && !e.treble;
    $('#eq').classList.toggle('on', !flat);
    $('#eq-label').textContent = t('sound');
  }
  async function loadEq() {
    if (!invoke) return;
    try { eqState = await invoke('get_eq'); } catch (_) { eqState = null; }
    renderEqButton();
  }
  const EQ_PRESETS = [
    ['soundOff', [0, 0, 0]], ['presetBass', [8, 0, 2]], ['presetVocal', [-2, 5, 3]],
    ['presetBright', [2, 0, 8]], ['presetLoud', [12, 4, 12]]
  ];
  $('#eq').onclick = () => openSheet((sh) => {
    sh.appendChild(h('h3', null, t('soundTitle')));
    const cur = Object.assign({ bass: 0, mid: 0, treble: 0 }, eqState && eqState.eq);
    const opts = h('div', 'options');
    const bands = {};
    const same = (v) => v[0] === cur.bass && v[1] === cur.mid && v[2] === cur.treble;
    const markPresets = () => opts.querySelectorAll('button').forEach((b, i) => b.classList.toggle('on', same(EQ_PRESETS[i][1])));
    for (const [label, v] of EQ_PRESETS) {
      const b = h('button', null, t(label));
      b.type = 'button';
      b.onclick = () => {
        [cur.bass, cur.mid, cur.treble] = v;
        for (const k of ['bass', 'mid', 'treble']) bands[k].set(cur[k]);
        markPresets();
      };
      opts.appendChild(b);
    }
    sh.appendChild(opts);
    for (const k of ['bass', 'mid', 'treble']) {
      const row = h('div', 'eq-band');
      const lab = h('label', null, t(k));
      const r = h('input');
      r.type = 'range'; r.min = '-12'; r.max = '12'; r.step = '1'; r.id = 'eq-' + k;
      lab.htmlFor = r.id;
      const out = h('output');
      const set = (v) => { r.value = String(v); out.textContent = (v > 0 ? '+' : '') + v + ' dB'; };
      r.oninput = () => { cur[k] = parseInt(r.value, 10); set(cur[k]); markPresets(); };
      bands[k] = { set };
      set(cur[k]);
      row.append(lab, r, out);
      sh.appendChild(row);
    }
    markPresets();
    sh.appendChild(h('p', 'note', t('soundNote')));
    const ok = h('button', 'btn', t('apply'));
    ok.type = 'button';
    ok.style.width = '100%';
    ok.onclick = async () => {
      ok.disabled = true;
      try {
        const eq = await invoke('set_eq', { bass: cur.bass, mid: cur.mid, treble: cur.treble });
        eqState = Object.assign({}, eqState, { eq });
        renderEqButton();
        closeSheet();
        toast(t('soundApplied'));
      } catch (e) {
        ok.disabled = false;
        toast(String(e));
      }
    };
    sh.appendChild(ok);
  });

  // ---------- mini player ----------
  let nowVisible = true;
  function renderMini() {
    const mini = $('#mini');
    const show = !nowVisible;
    mini.hidden = !show;
    document.body.classList.toggle('has-mini', show);
    if (!show) return;
    const st = station(S.current);
    if (mini.dataset.id !== st.id) {
      fillLogo($('#mini-logo'), st);
      mini.dataset.id = st.id;
    }
    $('#mini-name').textContent = st.name;
    const sub = $('#mini-sub');
    sub.textContent = S.track || $('#now-status').textContent;
    sub.className = 'mini-sub' + (S.playing && !S.track ? ' live' : '');
    $('#mini-play use').setAttribute('href', S.want ? (S.output ? '#i-stop' : '#i-pause') : '#i-play');
    $('#mini-play').setAttribute('aria-label', S.want ? (S.output ? t('stop') : t('pause')) : t('play'));
  }
  if ('IntersectionObserver' in window) {
    new IntersectionObserver((entries) => {
      nowVisible = entries[entries.length - 1].isIntersecting;
      renderMini();
    }, { threshold: 0.1 }).observe($('.now'));
  }
  $('#mini-play').onclick = () => (S.want ? pause() : start());
  $('#mini-info').onclick = () => window.scrollTo({ top: 0, behavior: 'smooth' });

  // ---------- controls ----------
  $('#play').onclick = () => (S.want ? pause() : start());
  $('#prev').onclick = () => step(-1);
  $('#next').onclick = () => step(1);
  $('#lang').onclick = () => {
    S.lang = S.lang === 'en' ? 'tr' : 'en';
    store.set('lang', S.lang);
    applyLang();
  };

  function applyLang() {
    document.documentElement.lang = S.lang;
    $('#lang').textContent = S.lang === 'en' ? 'TR' : 'EN';
    $('#lang').setAttribute('aria-label', t('lang'));
    $('#prev').setAttribute('aria-label', t('prev'));
    $('#next').setAttribute('aria-label', t('next'));
    renderOutput();
    renderSleep();
    renderPanel();
    if (!S.want) setStatus(t('ready'));
  }

  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && S.output) refreshDevice();
  });

  renderDial();
  applyLang();
  if (tauriInvoke) {
    if (S.output) refreshDevice();
  } else {
    fetch('api/ping', { cache: 'no-store' })
      .then((r) => (r.ok ? r.json() : null))
      .catch(() => null)
      .then((j) => {
        if (j && j.ok) {
          invoke = httpInvoke;
          loadEq();
          loadPresets();
          if (S.output) refreshDevice();
        } else if (S.output) {
          S.output = null;
        }
        renderOutput();
        renderNow();
      });
  }
})();
