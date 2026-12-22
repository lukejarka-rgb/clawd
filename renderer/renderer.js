(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;

  const clawd = document.getElementById('clawd');
  const stage = document.getElementById('stage');
  const eyes = document.getElementById('eyes');
  const bodySvg = document.getElementById('body-svg');
  const coffeeStation = document.getElementById('coffee-station');

  // The artwork is drawn on a 220x260 stage; shrink it to the window's size.
  const fit = () => { stage.style.transform = `scale(${window.innerWidth / 220})`; };
  fit();
  window.addEventListener('resize', fit);
  clawd.style.setProperty('--type-speed', '0.15s');
  clawd.style.setProperty('--read-speed', '1.2s');

  const rand = (min, max) => min + Math.random() * (max - min);
  const pick = (list) => list[Math.floor(Math.random() * list.length)];

  let bounds = { x: 0, y: 0, width: window.innerWidth, height: window.innerHeight };
  const refreshBounds = async () => { bounds = await invoke('get_window_bounds'); };
  refreshBounds();

  // ---------------- interruptible steps ----------------
  // Clicking or dragging bumps `run`; whatever Clawd was doing then stops.

  const INTERRUPTED = Symbol('interrupted');
  let run = 0;

  function wait(ms) {
    const mine = run;
    return new Promise((resolve, reject) => {
      setTimeout(() => (mine === run ? resolve() : reject(INTERRUPTED)), ms);
    });
  }

  function pose(classes) {
    clawd.className = 'interactive ' + classes;
    stage.className = '';
    coffeeStation.classList.toggle('visible', classes === 'state-action');
    eyes.style.transform = '';
  }

  const rest = () => pose('state-awake idle-rest');

  // ---------------- walking ----------------

  const SPEED = 45; // points per second

  async function walk() {
    const area = await invoke('get_roam_area');
    await refreshBounds();
    const from = { x: bounds.x, y: bounds.y };
    const minX = area.x;
    const minY = area.y;
    const maxX = area.x + area.width - bounds.width;
    const maxY = area.y + area.height - bounds.height;
    const clamp = (v, lo, hi) => Math.max(lo, Math.min(v, hi));

    // Head for whichever side has room; mostly sideways, drifting up or down.
    const room = { left: from.x - minX, right: maxX - from.x };
    let dir = Math.random() < 0.5 ? -1 : 1;
    if (dir < 0 && room.left < 80) dir = 1;
    if (dir > 0 && room.right < 80) dir = -1;
    const distance = rand(80, 450);
    const to = {
      x: clamp(from.x + dir * distance, minX, maxX),
      y: clamp(from.y + rand(-0.5, 0.5) * distance, minY, maxY),
    };

    const length = Math.hypot(to.x - from.x, to.y - from.y);
    if (length < 5) return;
    pose('state-walk' + (to.x < from.x ? ' walk-left' : ''));

    let travelled = 0;
    let last = performance.now();
    while (travelled < length) {
      await wait(16);
      const now = performance.now();
      // Cap the step so Clawd never teleports after being paused.
      travelled = Math.min(length, travelled + SPEED * Math.min(now - last, 50) / 1000);
      last = now;
      const t = travelled / length;
      bounds.x = from.x + (to.x - from.x) * t;
      bounds.y = from.y + (to.y - from.y) * t;
      invoke('walk_to', { x: Math.round(bounds.x), y: Math.round(bounds.y) });
    }
  }

  // ---------------- random stuff ----------------

  async function poses(steps) {
    for (const [classes, ms] of steps) {
      pose(classes);
      await wait(ms);
    }
  }

  async function atDesk(steps) {
    pose('state-action');
    await wait(rand(4000, 9000));
    for (const [cls, ms] of steps) {
      stage.className = cls;
      await wait(ms);
    }
    stage.className = '';
    await wait(rand(2000, 5000));
  }

  const ACTIVITIES = {
    lookAround: () => poses([
      ['state-awake idle-look-right', 2000],
      ['state-awake idle-rest', 700],
      ['state-awake idle-look-left', 2000],
    ]),
    scratch: () => poses([['state-awake idle-scratch', 1800]]),
    bounce: () => poses([['state-happy', 2200], ['state-happy settling', 500]]),
    thugLife: () => poses([
      ['state-awake idle-thug-on', 500],
      ['state-awake idle-thug-pose', 3000],
      ['state-awake idle-thug-off', 500],
    ]),
    dance: () => poses([['state-awake vibing', rand(6000, 14000)]]),
    photo: () => poses([['state-cheese', 2500]]),
    nap: () => poses([['state-drowsy', 4500], ['state-asleep', rand(12000, 35000)]]),
    parachute: () => poses([
      ['state-awake idle-ignored-click', 500],
      ['state-awake idle-ignored-press', 300],
      ['state-awake idle-ignored-drop', 1400],
      ['state-awake idle-ignored-hold', 4000],
      ['state-awake idle-ignored-away', 900],
    ]),
    coffee: () => atDesk([
      ['coffee-pour', 2500], ['coffee-grab', 1000], ['coffee-drink', 1200],
      ['coffee-sip', 1500], ['coffee-return', 800],
    ]),
    stretch: () => atDesk([
      ['stretch-lean', 800], ['stretch-up', 600], ['stretch-hold', 2000],
      ['stretch-yawn', 1500], ['stretch-return', 600],
    ]),
  };

  let lastActivity = null;

  async function live(first) {
    const mine = ++run;
    try {
      if (first) await first();
      for (;;) {
        rest();
        await wait(rand(1500, 8000));
        if (Math.random() < 0.55) {
          await walk();
        } else {
          lastActivity = pick(Object.keys(ACTIVITIES).filter((a) => a !== lastActivity));
          await ACTIVITIES[lastActivity]();
        }
      }
    } catch (e) {
      if (e === INTERRUPTED) return;
      console.error(e);
      if (mine === run) setTimeout(() => { if (mine === run) live(); }, 2000);
    }
  }

  // ---------------- eyes follow the cursor while resting ----------------

  listen('cursor-pos', ({ payload }) => {
    if (!clawd.classList.contains('idle-rest')) return;
    const rect = bodySvg.getBoundingClientRect();
    const dx = payload.x - bounds.x - (rect.left + (7 / 15) * rect.width);
    const dy = payload.y - bounds.y - (rect.top + (9 / 16) * rect.height);
    const dist = Math.hypot(dx, dy) || 1;
    const reach = Math.min(dist, 150) / 150;
    eyes.style.transform = `translate(${(dx / dist * reach).toFixed(2)}px, ${(dy / dist * reach).toFixed(2)}px)`;
  });

  // ---------------- click, drag, right-click ----------------

  let press = null;

  clawd.addEventListener('mousedown', (e) => {
    if (e.button !== 0 || e.ctrlKey) return;
    run++; // stand still while held
    rest();
    press = { x: e.screenX, y: e.screenY, moved: false };
    invoke('drag_start', { offsetX: e.screenX - bounds.x, offsetY: e.screenY - bounds.y });
  });

  window.addEventListener('mousemove', (e) => {
    if (!press) return;
    if (Math.hypot(e.screenX - press.x, e.screenY - press.y) > 4) press.moved = true;
    if (!press.moved) return;
    clawd.classList.add('dragging');
    invoke('drag_move', { screenX: e.screenX, screenY: e.screenY });
  });

  window.addEventListener('mouseup', async () => {
    if (!press) return;
    const { moved } = press;
    press = null;
    invoke('drag_end');
    await refreshBounds();
    live(moved ? null : ACTIVITIES.bounce);
  });

  window.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    invoke('show_menu');
  });

  live();
})();
