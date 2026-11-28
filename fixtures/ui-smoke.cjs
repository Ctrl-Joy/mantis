const { chromium } = require('playwright');
(async () => {
  const pid = process.argv[2];
  const b = await chromium.launch();
  const p = await b.newPage({ viewport: { width: 1440, height: 900 } });
  const errors = [];
  p.on('console', m => { if (m.type() === 'error') errors.push(m.text()); });
  p.on('response', r => { if (r.url().includes('/api/') && r.status() >= 400) errors.push(`${r.status()} ${r.url()}`); });
  await p.goto('http://localhost:8080/');
  await p.getByRole('button', { name: /dev login/i }).click();
  await p.waitForTimeout(1500);
  const shots = [['overview', '/'], ['repos', '/repos'], ['pr-summary', `/pulls/${pid}`], ['issues', '/issues'], ['analytics', '/analytics'], ['settings', '/settings']];
  for (const [n, u] of shots) { await p.goto('http://localhost:8080' + u); await p.waitForTimeout(2000); await p.screenshot({ path: `/tmp/claude-0/e2e/shots/${n}.png` }); }
  await p.goto(`http://localhost:8080/pulls/${pid}`); await p.waitForTimeout(1500);
  for (const tab of ['Files', 'Agents', 'Tests']) {
    await p.getByRole('tab', { name: new RegExp('^' + tab) }).first().click().catch(async () => { await p.getByText(tab, { exact: true }).first().click(); });
    await p.waitForTimeout(2000);
    await p.screenshot({ path: `/tmp/claude-0/e2e/shots/pr-${tab.toLowerCase()}.png` });
  }
  console.log(JSON.stringify([...new Set(errors)].slice(0, 20), null, 1));
  await b.close();
})();
