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
  let press = null;
  const refreshBounds = async () => { bounds = await invoke('get_window_bounds'); };
  refreshBounds();

  // ---------------- interruptible steps ----------------
  // Clicking or dragging bumps `run`; whatever Clawd was doing then stops.

  // ---------------- what he notices ----------------

  let papers = 0; // pages carried on his head, 0-3
  let music = false;
  let track = null;
  let battery = null; // { level, plugged }, or null without one
  const isLow = () => !!battery && !battery.plugged && battery.level <= 20;

  const INTERRUPTED = Symbol('interrupted');
  let run = 0;

  function wait(ms) {
    const mine = run;
    return new Promise((resolve, reject) => {
      setTimeout(() => (mine === run ? resolve() : reject(INTERRUPTED)), ms);
    });
  }

  function pose(classes) {
    clawd.className = 'interactive ' + classes
      + (music ? ' music' : '')
      + (isLow() ? ' low-battery' : '');
    // While he is copying, the new page has not reached his head yet
    if (!classes.includes('do-copy')) clawd.dataset.papers = papers;
    stage.className = '';
    coffeeStation.classList.toggle('visible', classes === 'state-action');
    eyes.style.transform = '';
  }

  // Front-facing pose, legs over the edge if he is sitting
  const awake = (classes) => 'state-awake ' + classes + (perch && sitting ? ' sitting' : '');
  const rest = () => pose(awake(music ? 'dance dance-groove' : 'idle-rest'));

  function moveTo(x, y) {
    bounds.x = x;
    bounds.y = y;
    invoke('walk_to', { x: Math.round(x), y: Math.round(y) });
  }

  const clamp = (v, lo, hi) => Math.max(lo, Math.min(v, Math.max(lo, hi)));

  // ---------------- standing on app windows ----------------
  // `perch` is the ledge of the front app window, or null for the open desktop.
  // `along` is how far along the ledge Clawd is, so he rides with the window.

  // Body and feet within the 220x260 artwork
  const BODY = { left: 66, right: 154, feet: 230 };

  let perch = null;
  let along = 0;
  let sitting = false;
  let hopping = false;

  const unit = () => bounds.width / 220;
  const maxAlong = () => perch.right - perch.left - (BODY.right - BODY.left) * unit();

  function perchSpot() {
    along = clamp(along, 0, maxAlong());
    return {
      x: perch.left + along - BODY.left * unit(),
      y: perch.y - BODY.feet * unit(),
    };
  }

  function standOnPerch() {
    const spot = perchSpot();
    moveTo(spot.x, spot.y);
  }

  // Jump in an arc from wherever he is onto the current ledge.
  async function hopToPerch() {
    await refreshBounds();
    if (!perch) return;
    const from = { x: bounds.x, y: bounds.y };
    along = from.x + BODY.left * unit() - perch.left;
    // Coming from the side, land a little way in rather than on the corner.
    if (along < 0 || along > maxAlong()) along = clamp(along, rand(0, 80), maxAlong() - rand(0, 80));

    const far = Math.hypot(perchSpot().x - from.x, perchSpot().y - from.y);
    if (far > 3) {
      const duration = clamp(far * 1.4, 350, 1100);
      const height = clamp(far * 0.25, 20, 90);
      sitting = false;
      pose('state-walk' + (perchSpot().x < from.x ? ' walk-left' : ''));
      hopping = true;
      try {
        for (let t = 0, last = performance.now(); t < 1;) {
          await wait(16);
          const now = performance.now();
          t = Math.min(1, t + Math.min(now - last, 50) / duration);
          last = now;
          if (!perch) return;
          const to = perchSpot(); // may still be moving
          moveTo(
            from.x + (to.x - from.x) * t,
            from.y + (to.y - from.y) * t - height * 4 * t * (1 - t),
          );
        }
      } finally {
        hopping = false;
      }
    }
    sitting = Math.random() < 0.5;
  }

  listen('perch', ({ payload }) => {
    const before = perch;
    perch = payload;
    if (press) return; // being held; sorted out on release
    if (perch && before && perch.id === before.id) {
      const moved = perch.left !== before.left || perch.y !== before.y || perch.right !== before.right;
      if (moved && !hopping) standOnPerch();
    } else if (perch) {
      live(hopToPerch);
    } else if (before) {
      sitting = false;
      live(); // window closed: carry on across the desktop
    }
  });

  // ---------------- walking ----------------

  const speed = () => (isLow() ? 24 : 45); // points per second

  async function walkOnPerch() {
    sitting = false;
    const room = { left: along, right: maxAlong() - along };
    let dir = Math.random() < 0.5 ? -1 : 1;
    if (dir < 0 && room.left < 40) dir = 1;
    if (dir > 0 && room.right < 40) dir = -1;
    const target = clamp(along + dir * rand(60, 400), 0, maxAlong());
    if (Math.abs(target - along) < 5) return;
    dir = Math.sign(target - along);
    pose('state-walk' + (dir < 0 ? ' walk-left' : ''));

    let last = performance.now();
    while (perch && (target - along) * dir > 0) {
      await wait(16);
      const now = performance.now();
      along += dir * speed() * Math.min(now - last, 50) / 1000;
      last = now;
      if ((target - along) * dir <= 0) along = target;
      if (!perch) return;
      const before = along;
      standOnPerch();
      if (along !== before) return; // the window shrank under him
    }
  }

  async function walk() {
    if (perch) return walkOnPerch();
    const area = await invoke('get_roam_area');
    await refreshBounds();
    const from = { x: bounds.x, y: bounds.y };
    const minX = area.x;
    const minY = area.y;
    const maxX = area.x + area.width - bounds.width;
    const maxY = area.y + area.height - bounds.height;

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
      travelled = Math.min(length, travelled + speed() * Math.min(now - last, 50) / 1000);
      last = now;
      const t = travelled / length;
      moveTo(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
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
    dance: async () => {
      let previous = null;
      for (let i = 0, n = 2 + Math.floor(rand(0, 3)); i < n; i++) {
        previous = pick(['groove', 'hop', 'spin', 'wave', 'bop'].filter((m) => m !== previous));
        await poses([['state-awake dance dance-' + previous, rand(2400, 5000)]]);
      }
    },
    photo: () => poses([['state-cheese', 2500]]),
    nap: () => poses([['state-drowsy', 4500], ['state-asleep', rand(12000, 35000)]]),
    coffee: () => atDesk([
      ['coffee-pour', 2500], ['coffee-grab', 1000], ['coffee-drink', 1200],
      ['coffee-sip', 1500], ['coffee-return', 800],
    ]),
    stretch: () => atDesk([
      ['stretch-lean', 800], ['stretch-up', 600], ['stretch-hold', 2000],
      ['stretch-yawn', 1500], ['stretch-return', 600],
    ]),
  };

  // ---------------- reactions ----------------

  const REACTIONS = {
    copy: () => poses([[awake('do-copy'), 1600], [awake('do-catch'), 650]]),
    paste: () => poses([[awake('do-paste'), 2000]]),
    plugIn: () => poses([
      [awake('do-plug'), 600],
      [awake('do-charge'), 2800],
      [awake('idle-rest show-battery'), 700],
    ]),
    unplug: () => poses([[awake('do-unplug'), 2600]]),
    low: () => poses([[awake('do-low'), 3200]]),
    full: () => poses([['state-happy show-battery', 2200], ['state-happy settling show-battery', 900]]),
    musicOn: async () => {
      await poses([[awake('idle-rest do-headphones'), 750]]);
      sitting = false;
      await ACTIVITIES.dance();
    },
    musicOff: () => poses([[awake('idle-rest do-headphones-off'), 900]]),
    newSong: () => poses([['state-awake dance dance-spin do-newsong', 1200]]),
  };

  // Something happened: drop everything and react. If he is mid-jump or being
  // held, he reacts as soon as he is free.
  let pending = null;
  function react(name) {
    if (press || hopping) pending = name;
    else live(REACTIONS[name]);
  }

  listen('copy', () => {
    papers = Math.min(3, papers + 1);
    react('copy');
  });

  listen('paste', () => {
    papers = Math.max(0, papers - 1);
    react('paste');
  });

  listen('mood', ({ payload }) => {
    const was = { battery, music, track, low: isLow() };
    battery = payload.battery;
    music = payload.playing;
    track = payload.track;

    if (battery) {
      const { level, plugged } = battery;
      clawd.style.setProperty('--level', level / 100);
      clawd.dataset.battery = level <= 20 ? 'low' : level <= 50 ? 'mid' : 'ok';
      document.getElementById('battery-text').textContent = level;
    }

    if (battery && was.battery && battery.plugged !== was.battery.plugged) {
      react(battery.plugged ? 'plugIn' : 'unplug');
    } else if (isLow() && !was.low) {
      react('low');
    } else if (battery?.plugged && was.battery && battery.level === 100 && was.battery.level < 100) {
      react('full');
    } else if (music !== was.music) {
      react(music ? 'musicOn' : 'musicOff');
    } else if (music && was.track && track !== was.track) {
      react('newSong');
    }
  });

  // ---------------- updates ----------------

  const bubble = document.getElementById('bubble');
  const UPDATE_TEXT = {
    checking: 'Checking…',
    updating: 'Updating…',
    latest: 'Up to date!',
    failed: 'Couldn’t update',
  };
  let bubbleTimer = null;

  listen('update', ({ payload }) => {
    const text = UPDATE_TEXT[payload];
    clearTimeout(bubbleTimer);
    bubble.classList.toggle('show', !!text);
    if (!text) return;
    bubble.textContent = text;
    // The first two are followed by another message; do not wait forever for it
    const last = payload === 'latest' || payload === 'failed';
    bubbleTimer = setTimeout(() => bubble.classList.remove('show'), last ? 3500 : 130000);
  });

  // What he might do next, depending on how he feels
  function options() {
    if (isLow()) return ['nap', 'nap', 'lookAround', 'low', 'low', 'scratch'];
    if (music) return ['dance', 'dance', 'dance', 'coffee', 'bounce', 'photo'];
    return Object.keys(ACTIVITIES);
  }

  // Sit on the edge of the window, legs dangling
  const sit = async () => {
    sitting = true;
    const steps = [];
    for (let i = 0, n = 2 + Math.floor(rand(0, 4)); i < n; i++) {
      steps.push([music ? 'state-awake dance dance-groove sitting' : 'state-awake idle-rest sitting', rand(2500, 6000)]);
      if (music) continue;
      steps.push([pick([
        'state-awake idle-look-left sitting',
        'state-awake idle-look-right sitting',
      ]), rand(2000, 5000)]);
    }
    await poses(steps);
  };

  let lastActivity = null;

  async function live(first) {
    const mine = ++run;
    try {
      if (first) await first();
      for (;;) {
        while (pending) {
          const next = pending;
          pending = null;
          await REACTIONS[next]();
        }
        rest();
        await wait(rand(1500, 8000));
        const roll = Math.random();
        if (perch && roll < (music ? 0.15 : 0.35)) {
          await sit();
        } else if (roll < (perch ? 0.7 : 0.55) - (music ? 0.2 : 0)) {
          await walk();
        } else {
          sitting = false;
          lastActivity = pick(options().filter((a) => a !== lastActivity));
          await (ACTIVITIES[lastActivity] || REACTIONS[lastActivity])();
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
    sitting = false;
    if (moved) live(perch && hopToPerch);
    else live(ACTIVITIES.bounce);
  });

  window.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    invoke('show_menu');
  });

  live(ACTIVITIES.bounce); // says hello, also after an update
})();
