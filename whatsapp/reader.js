// Read-only WhatsApp Web bridge for the Navi, run on demand.
//   node reader.js pair   prints "QR <png base64>" (again each time WhatsApp renews it), then "READY" once linked
//   node reader.js day <YYYY-MM-DD>   prints the day's messages as JSON
// Env: NAVI_WA_DATA (session folder), NAVI_BROWSER (installed Chrome/Edge, so puppeteer downloads nothing).

const [mode, arg] = process.argv.slice(2);
const MAX_PER_CHAT = 300;
const log = (...a) => console.error('[wa]', ...a);
const p = (n) => String(n).padStart(2, '0');
const hhmm = (ts) => { const d = new Date(ts * 1000); return `${p(d.getHours())}:${p(d.getMinutes())}`; };

if (mode === 'selftest') {
  console.assert(hhmm(new Date('2026-09-24T12:05:00').getTime() / 1000) === '12:05', 'hhmm');
  console.log('selftest OK');
  process.exit(0);
}

const { Client, LocalAuth } = require('whatsapp-web.js');

const client = new Client({
  authStrategy: new LocalAuth({ dataPath: process.env.NAVI_WA_DATA }),
  puppeteer: { headless: true, executablePath: process.env.NAVI_BROWSER },
});
const quit = async (code) => { try { await client.destroy(); } catch (_) {} process.exit(code); };
setTimeout(() => { log('timeout'); quit(3); }, mode === 'pair' ? 300_000 : 240_000);

client.on('qr', async () => {
  if (mode !== 'pair') { console.log('NEEDS_PAIRING'); return quit(2); }
  // The login page's only canvas is the QR; a screenshot avoids shipping a QR encoder.
  const canvas = await client.pupPage.waitForSelector('canvas', { timeout: 15_000 }).catch(() => null);
  if (canvas) console.log('QR ' + await canvas.screenshot({ encoding: 'base64' }));
});
client.on('auth_failure', (m) => { log('auth_failure', m); console.log('NEEDS_PAIRING'); quit(2); });

client.on('ready', async () => {
  if (mode === 'pair') { console.log('READY'); return quit(0); }
  const start = new Date(`${arg}T00:00:00`).getTime() / 1000;
  const end = start + 86400;
  const out = [];
  for (const chat of await client.getChats()) {
    if (!chat.timestamp || chat.timestamp < start) continue;
    let msgs;
    try { msgs = await chat.fetchMessages({ limit: MAX_PER_CHAT }); } catch (e) { log('skip', chat.name, e.message); continue; }
    const day = msgs.filter((m) => m.timestamp >= start && m.timestamp < end).sort((a, b) => a.timestamp - b.timestamp);
    if (!day.length) continue;
    out.push({
      chat: chat.name || chat.id.user,
      group: chat.isGroup,
      messages: day.map((m) => ({
        time: hhmm(m.timestamp),
        from: m.fromMe ? 'EU' : (m._data && m._data.notifyName) || chat.name || 'contato',
        body: m.body || `[${m.type}]`,
      })),
    });
  }
  console.log(JSON.stringify(out));
  quit(0);
});

client.initialize().catch((e) => { log(e.message); quit(1); });
