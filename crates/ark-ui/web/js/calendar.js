import { h, clear, icon } from './dom.js';
import { draggable } from './drag.js';
import { readCalendar, calendarRange, dateInZone, shiftDate, eventsOnDay, layoutDay, minuteOfDay } from './calendar-data.js';

const DELIVERY = { deadline: 'Deadline', manual_reminder: 'Manual reminder', agent_run: 'Scheduled work', provider_schedule: 'Service schedule', event: 'Event' };
const STATES = { draft: 'Draft', planned: 'Planned', paused: 'Paused', running: 'Running', needs_you: 'Needs you', completed: 'Completed', failed: 'Failed', cancelled: 'Cancelled', unknown: 'Unknown', published: 'Reported published' };
const NARROW = 600;
const SLOT = 30;
const dateLabel = date => new Intl.DateTimeFormat(undefined, { timeZone: 'UTC', weekday: 'short', year: 'numeric', month: 'short', day: 'numeric' }).format(new Date(`${date}T00:00:00Z`));

export function registerCalendar(ark) {
  ark.artifactViewer({
    id: 'calendar', label: 'Calendar', primary: true, wide: true, presents: ['calendar'],
    match: artifact => /\.calendar\.json$/i.test(artifact.name),
    render(el, artifact, api) {
      let alive = true, control;
      const status = h('p', { role: 'status' }, 'Loading calendar'); el.append(status);
      const load = async () => {
        if (!Number.isSafeInteger(artifact.size) || artifact.size < 0 || artifact.size > 1048576) throw new Error('Calendar exceeds the 1 MiB limit');
        const result = await api.call('artifact', { id: artifact.id, offset: 0, length: 1048576, hex: true });
        if (!alive) return;
        if (result.artifact?.id !== artifact.id || result.artifact?.kind !== artifact.kind || result.artifact?.name !== artifact.name || result.artifact?.size !== artifact.size || result.total !== artifact.size || result.offset !== 0 || result.length !== artifact.size || typeof result.hex !== 'string' || result.hex.length !== artifact.size * 2 || !/^(?:[0-9a-f]{2})*$/i.test(result.hex)) throw new Error('Calendar snapshot is incomplete or changed');
        const bytes = Uint8Array.from(result.hex.match(/../g) || [], byte => parseInt(byte, 16));
        let text;
        try { text = new TextDecoder('utf-8', { fatal: true }).decode(bytes); }
        catch { throw new Error('Calendar is not valid UTF-8'); }
        status.remove(); control = calendarView(el, { text }, 'Raw');
      };
      void load().catch(error => { if (alive) status.textContent = String(error.message); });
      return { focus: () => control?.focus(), dispose() { alive = false; control?.dispose(); status.remove(); } };
    },
  });
}

const dated = (date, options) => new Intl.DateTimeFormat(undefined, { timeZone: 'UTC', ...options }).format(new Date(`${date}T00:00:00Z`));
const clock = minutes => `${String(Math.floor(minutes / 60)).padStart(2, '0')}:${String(minutes % 60).padStart(2, '0')}`;

/// The one calendar of the page: a `*.calendar.json` file and the Tasks view both draw it.
/// A file passes its `text`. A view passes `options`:
/// `head`: where the period and its arrows go; the view then owns the Month, Week, Day switch
/// (`setMode`, `onMode`) and the page has no title or snapshot line.
/// `range(from, to)`: the dates now shown, `to` excluded. `select(event, button)`: an event was
/// opened; without it the details open in place. `slot(date, time)`: an empty half hour was
/// picked. `face(event)`: the mark before an event's words. `drag(event)`: what dragging it does
/// (drag.js), or null. `bind(button, event)`: each event as it is drawn. `more(day, button)`:
/// the month is all there is, and a date or "3 more" lists its day here instead of its hours.
/// `date`: a day of the period to start on. `words(event)`: what is read after its title.
export function calendarView(el, file, sourceLabel = 'Source', options = {}) {
  const root = h('section.cal', { 'aria-label': 'Calendar', 'data-embedded': options.head ? 'true' : null });
  el.append(root);
  let data, date = options.date, mode = options.mode || 'month', selected = null, scroll = null, narrow = false, lastRange = '';
  const eventButtons = new Map();
  const time = (ms, zone = true) => new Intl.DateTimeFormat(undefined, { timeZone: data.timezone, hour: 'numeric', minute: '2-digit', ...(zone ? { timeZoneName: 'short' } : {}) }).format(ms);
  const today = () => dateInZone(Date.now(), data.timezone);

  const changedRange = () => {
    const days = calendarRange(date, mode), range = `${days[0]}:${days.at(-1)}`;
    if (range !== lastRange) { lastRange = range; options.range?.(days[0], shiftDate(days.at(-1), 1)); }
  };

  function show(nextMode, nextDate = date) {
    if (nextMode !== mode) scroll = null;
    mode = nextMode; date = nextDate; selected = null;
    draw();
    options.onMode?.(mode);
  }

  function move(direction) {
    selected = null;
    if (mode === 'month') {
      const next = new Date(`${date.slice(0, 7)}-01T00:00:00Z`);
      next.setUTCMonth(next.getUTCMonth() + direction);
      date = next.toISOString().slice(0, 10);
    } else date = shiftDate(date, direction * (mode === 'week' ? 7 : 1));
    draw();
    (options.head || root).querySelector(`[aria-label="${direction < 0 ? 'Previous' : 'Next'} period"]`).focus();
  }

  function when(event) {
    const day = ms => dateLabel(dateInZone(ms, data.timezone));
    if (event.all_day) {
      const last = shiftDate(event.end, -1);
      return last === event.start ? dateLabel(event.start) : `${dateLabel(event.start)} to ${dateLabel(last)}`;
    }
    const start = `${day(event.start_ms)} ${time(event.start_ms)}`;
    if (!event.end_known) return start;
    return day(event.start_ms) === day(event.end_ms) ? `${day(event.start_ms)} ${time(event.start_ms, false)} to ${time(event.end_ms)}` : `${start} to ${day(event.end_ms)} ${time(event.end_ms)}`;
  }

  function details(event, body) {
    const back = h('button.btn.ghost.small', { type: 'button', onclick: () => { selected = null; draw(); eventButtons.get(event.id)?.focus(); } }, 'Back to calendar');
    const heading = h('h2', { tabindex: '-1' }, event.title);
    const rows = h('dl.cal-facts');
    for (const [key, value] of [['When', when(event)], ['Timezone', data.timezone], ['Delivery', DELIVERY[event.delivery]], ['State', STATES[event.state]], ['Agent', event.agent], ['Place', event.place], ['Account', event.account], ['Next action', event.next_action], ['Draft', event.draft], ['Receipt', event.receipt], ['Source', event.source_record], ['Revision', event.source_revision]]) {
      if (value) rows.append(h('dt', key), h('dd', value));
    }
    body.append(h('section.cal-detail', { 'aria-label': 'Item details' }, back, heading, rows));
    heading.focus();
  }

  function eventButton(event, extra = {}) {
    const words = options.words ? options.words(event) : [event.count ? `${event.count} times` : event.all_day ? 'All day' : time(event.start_ms, false), event.state === 'planned' ? '' : STATES[event.state]].filter(Boolean).join(', ');
    const button = h('button.cal-event', {
      type: 'button', 'data-event': event.id, 'data-state': event.state, 'data-delivery': event.delivery, 'data-count': event.count, 'aria-label': [event.title, words].filter(Boolean).join(', '), title: event.title, ...extra,
      onclick: () => { if (options.select) options.select(event, button); else { selected = event; draw(); } },
    }, options.face?.(event) || h('span.cal-dot', { 'aria-hidden': 'true' }),
      h('span.cal-event-title', event.title),
      h('span.cal-event-time', event.count ? `\u00d7${event.count}` : event.all_day ? '' : time(event.start_ms, false)));
    const drag = options.drag?.(event);
    if (drag) draggable(button, drag);
    options.bind?.(button, event);
    eventButtons.set(event.id, button);
    return button;
  }

  const dayGroup = (day, items, ...children) => h('section.cal-date-group', {
    'data-date': day, 'data-outside': String(mode === 'month' && day.slice(0, 7) !== date.slice(0, 7)), 'data-empty': String(!items.length), 'data-today': day === today() ? 'true' : null, 'aria-label': dateLabel(day),
  }, ...children);
  const openDay = (day, from) => { if (options.more) return options.more(day, from); show('day', day); root.querySelector('.cal-event, .cal-hours')?.focus(); };
  const dayButton = (day, ...children) => h('button.cal-date', {
    type: 'button', 'aria-label': dateLabel(day), 'aria-current': day === today() ? 'date' : null, disabled: mode === 'day' || (!!options.more && !eventsOnDay(data.events, day, data.timezone).length),
    onclick: event => openDay(day, event.currentTarget),
  }, ...children);

  /// Month, and every period on a narrow page: dates with their events under them.
  function dates(days) {
    const grid = h(`div.cal-days.${mode}`, { 'data-list': narrow ? 'true' : null });
    for (const day of days) {
      const items = eventsOnDay(data.events, day, data.timezone);
      const visible = narrow || items.length <= 4 ? items : items.slice(0, 3);
      grid.append(dayGroup(day, items,
        dayButton(day, narrow ? dateLabel(day) : h('span.cal-date-number', String(Number(day.slice(-2))))),
        ...visible.map(event => eventButton(event)),
        visible.length < items.length ? h('button.cal-more', { type: 'button', 'aria-label': `${items.length - visible.length} more items on ${dateLabel(day)}`, onclick: event => openDay(day, event.currentTarget) }, `${items.length - visible.length} more`) : null));
    }
    const weekdays = mode === 'month' && !narrow ? h('div.cal-weekdays', { 'aria-hidden': 'true' }, days.slice(0, 7).map(day => h('span', dated(day, { weekday: 'short' })))) : null;
    return [weekdays, grid];
  }

  /// Week and Day: hours down, dates across, an event as tall as it lasts.
  function hours(days) {
    const byDay = days.map(day => eventsOnDay(data.events, day, data.timezone));
    const columns = { style: { '--days': String(days.length) } };
    const heads = days.length === 1 ? null : h('div.cal-row.cal-heads', columns, h('span'), days.map(day => dayButton(day, h('span.cal-weekday', dated(day, { weekday: 'short' })), h('span.cal-date-number', String(Number(day.slice(-2)))))));
    const allDay = byDay.some(items => items.some(event => event.all_day))
      ? h('div.cal-row.cal-allday', columns, h('span'), byDay.map(items => h('div', items.filter(event => event.all_day).map(event => eventButton(event))))) : null;
    const grid = h(`div.cal-row.cal-days.${mode}`, columns, h('div.cal-ruler', { 'aria-hidden': 'true' }, Array.from({ length: 23 }, (_, i) => h('span', { style: { top: `${(i + 1) / 24 * 100}%` } }, new Intl.DateTimeFormat(undefined, { timeZone: 'UTC', hour: 'numeric' }).format((i + 1) * 3600000)))));
    days.forEach((day, i) => {
      const timed = byDay[i].filter(event => !event.all_day).map(event => {
        const from = dateInZone(event.start_ms, data.timezone) < day ? 0 : minuteOfDay(event.start_ms, data.timezone);
        const to = !event.end_known ? from + SLOT : dateInZone(event.end_ms, data.timezone) > day ? 1440 : minuteOfDay(event.end_ms, data.timezone);
        return { event, span: [from, Math.min(1440, Math.max(to, from + SLOT))] };
      });
      const column = dayGroup(day, byDay[i], layoutDay(timed).map(({ event, span, column, columns: across }) => eventButton(event, {
        'data-short': span[1] - span[0] < 45 ? 'true' : null,
        style: { top: `${span[0] / 14.4}%`, height: `${(span[1] - span[0]) / 14.4}%`, left: `${column / across * 100}%`, width: `${100 / across}%` },
      })));
      if (day === today()) column.append(h('div.cal-now', { 'aria-hidden': 'true', style: { top: `${minuteOfDay(Date.now(), data.timezone) / 14.4}%` } }));
      if (options.slot) pickSlot(column, day);
      grid.append(column);
    });
    const pane = h('div.cal-hours', { tabindex: '-1', onscroll: () => { scroll = pane.scrollTop; } }, grid);
    return [heads, allDay, pane];
  }

  /// The half hour under the pointer shows where a new item would go; a click takes it. Time
  /// that has passed offers nothing.
  function pickSlot(column, day) {
    const ghost = h('div.cal-ghost', { 'aria-hidden': 'true', hidden: true });
    column.append(ghost);
    const at = event => {
      if (event.target !== column) return null;
      const box = column.getBoundingClientRect();
      const minutes = Math.max(0, Math.min(1440 - SLOT, Math.floor((event.clientY - box.top) / box.height * 1440 / SLOT) * SLOT));
      return day > today() || (day === today() && minutes > minuteOfDay(Date.now(), data.timezone)) ? minutes : null;
    };
    column.addEventListener('pointermove', event => {
      const minutes = event.pointerType === 'mouse' ? at(event) : null;
      ghost.hidden = minutes == null;
      if (minutes != null) { ghost.style.top = `${minutes / 14.4}%`; ghost.textContent = clock(minutes); }
    });
    column.addEventListener('pointerleave', () => { ghost.hidden = true; });
    column.addEventListener('click', event => { const minutes = at(event); if (minutes != null) options.slot(day, clock(minutes)); });
  }

  function navigation(label) {
    const arrow = (direction, name) => h('button.icon-btn.small', { type: 'button', 'aria-label': `${direction < 0 ? 'Previous' : 'Next'} period`, onclick: () => move(direction) }, icon(name));
    const nav = h('nav.cal-nav', { 'aria-label': 'Calendar dates' },
      h('h2', { 'aria-live': 'polite', tabindex: '-1' }, label),
      arrow(-1, 'chevron-left'), arrow(1, 'chevron-right'));
    const now = h('button.btn.ghost.small.cal-today', { type: 'button', onclick: () => { date = today(); selected = null; scroll = null; draw(); (options.head || root).querySelector('.cal-nav h2').focus(); } }, 'Today');
    now.disabled = calendarRange(date, mode).includes(today()) && (mode !== 'month' || date.slice(0, 7) === today().slice(0, 7));
    nav.append(now);
    return nav;
  }

  function draw() {
    const kept = root.contains(document.activeElement) ? [...eventButtons].find(([, button]) => button === document.activeElement)?.[0] : null;
    clear(root); eventButtons.clear();
    if (!data) return;
    changedRange();
    const days = calendarRange(date, mode);
    const label = mode === 'month' ? dated(date, { month: 'long', year: 'numeric' })
      : mode === 'week' ? new Intl.DateTimeFormat(undefined, { timeZone: 'UTC', month: 'short', day: 'numeric', year: 'numeric' }).formatRange(new Date(`${days[0]}T00:00:00Z`), new Date(`${days[6]}T00:00:00Z`))
      : dated(date, { weekday: 'long', month: 'long', day: 'numeric' });
    if (options.head) { clear(options.head); options.head.append(navigation(label)); }
    else {
      const modes = h('div.segs', { role: 'group', 'aria-label': 'Calendar view' }, ['month', 'week', 'day'].map(value => h('button.seg', { type: 'button', 'aria-pressed': String(value === mode), 'data-mode': value, onclick: () => { show(value); root.querySelector(`[data-mode="${value}"]`).focus(); } }, value[0].toUpperCase() + value.slice(1))));
      const snapshot = new Intl.DateTimeFormat(undefined, { timeZone: data.timezone, dateStyle: 'medium', timeStyle: 'short' }).format(data.generated_ms);
      root.append(h('header.cal-head', h('div', h('h1', data.title), h('span.cal-snapshot', `Snapshot ${snapshot} \u00b7 ${data.timezone}`)), modes), navigation(label));
    }
    const body = h('div.cal-body', { 'data-mode': mode }); root.append(body);
    if (selected) { details(selected, body); return; }
    const listed = mode === 'month' || (mode === 'week' && narrow);
    for (const part of listed ? dates(days) : hours(days)) if (part) body.append(part);
    if (listed && narrow && !data.events.some(event => days.includes(event.all_day ? event.start : dateInZone(event.start_ms, data.timezone)))) body.append(h('p.cal-empty', `Nothing planned ${mode === 'month' ? 'this month' : 'this week'}`));
    const pane = body.querySelector('.cal-hours');
    if (pane) {
      const first = Math.min(...days.flatMap(day => eventsOnDay(data.events, day, data.timezone).filter(event => !event.all_day).map(event => minuteOfDay(event.start_ms, data.timezone))), 8 * 60);
      pane.scrollTop = scroll ?? Math.max(0, (days.includes(today()) ? Math.max(0, minuteOfDay(Date.now(), data.timezone) - 120) : first - 30) / 1440 * pane.scrollHeight);
    }
    if (kept) eventButtons.get(kept)?.focus({ preventScroll: true });
  }

  function update(next) {
    try {
      data = next.data || readCalendar(next.text);
      date ||= today();
      if (selected) selected = data.events.find(event => event.id === selected.id) || null;
      draw();
    } catch (error) {
      data = null; selected = null; clear(root);
      root.append(h('h2', 'Calendar is unavailable'), h('p', String(error.message)), sourceLabel ? h('p', `Open ${sourceLabel} to inspect this file.`) : null);
    }
  }
  const sized = new ResizeObserver(() => {
    if (!root.clientWidth || (root.clientWidth < NARROW) === narrow) return;
    narrow = !narrow; requestAnimationFrame(draw);
  });
  narrow = root.clientWidth > 0 && root.clientWidth < NARROW;
  sized.observe(root);
  update(file);
  return {
    update, setMode: value => { if (value !== mode) show(value); }, when, go: day => show(mode, day),
    date: () => date,
    focus: () => ({ surface: { kind_tag: 'calendar', title: data?.title || 'Calendar' } }),
    dispose() { sized.disconnect(); root.remove(); },
  };
}
