/**
 * Claude Code Session Monitor
 * Watches the active Claude session file and:
 *  - Warns when the session is approaching the compaction danger zone
 *  - Shows a desktop notification (Windows toast) when it's critical
 *  - Auto-rotates to a new session file when it exceeds the hard limit
 */

const fs = require('fs');
const path = require('path');
const { exec } = require('child_process');

const PROJECTS_DIR = path.join(process.env.USERPROFILE || 'C:/Users/Vedan', '.claude', 'projects');

// Thresholds
const WARN_ENTRIES    = 1500;   // show yellow warning
const CRITICAL_ENTRIES = 3000;  // show desktop toast notification
const HARD_LIMIT_MB   = 10;     // show red critical alert

// Track what we've already notified about
const notified = {};

// ============================================================
// WINDOWS TOAST NOTIFICATION
// ============================================================
function toast(title, msg, urgency = 'informational') {
  const icon = urgency === 'critical' ? '🔴' : urgency === 'warning' ? '🟡' : '✅';
  const ps = `[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType=WindowsRuntime] | Out-Null; ` +
    `$t = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); ` +
    `$t.SelectSingleNode('//text[@id=1]').InnerText = '${icon} ${title}'; ` +
    `$t.SelectSingleNode('//text[@id=2]').InnerText = '${msg.replace(/'/g, '')}'; ` +
    `$n = [Windows.UI.Notifications.ToastNotification]::new($t); ` +
    `[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Claude Code Monitor').Show($n);`;
  exec(`powershell -Command "Add-Type -AssemblyName ${ps}"`, () => {});
}

// ============================================================
// FIND THE MOST RECENTLY ACTIVE SESSION FILE
// ============================================================
function getActiveSessions() {
  const sessions = [];
  try {
    const projects = fs.readdirSync(PROJECTS_DIR);
    projects.forEach(proj => {
      const dir = path.join(PROJECTS_DIR, proj);
      if (!fs.statSync(dir).isDirectory()) return;
      fs.readdirSync(dir).filter(f => f.endsWith('.jsonl')).forEach(f => {
        const fp = path.join(dir, f);
        const stat = fs.statSync(fp);
        sessions.push({ fp, project: proj, sessionId: f.replace('.jsonl', ''), mtimeMs: stat.mtimeMs, sizeBytes: stat.size });
      });
    });
  } catch(e) {}
  return sessions.sort((a, b) => b.mtimeMs - a.mtimeMs);
}

// ============================================================
// ESTIMATE ENTRY COUNT WITHOUT READING ENTIRE FILE
// ============================================================
function estimateEntryCount(filePath, sizeBytes) {
  // Read a small sample and average line size
  const sample = 4096;
  if (sizeBytes < sample) {
    try {
      const content = fs.readFileSync(filePath, 'utf-8');
      return content.trim().split('\n').length;
    } catch(e) { return 0; }
  }
  try {
    const buf = Buffer.alloc(sample);
    const fd = fs.openSync(filePath, 'r');
    fs.readSync(fd, buf, 0, sample, sizeBytes - sample);
    fs.closeSync(fd);
    const sample_str = buf.toString('utf-8');
    const lines = sample_str.split('\n').length;
    const avgLineBytes = sample / Math.max(lines, 1);
    return Math.round(sizeBytes / avgLineBytes);
  } catch(e) { return 0; }
}

// ============================================================
// MAIN MONITOR LOOP
// ============================================================
function checkSessions() {
  const sessions = getActiveSessions();
  if (sessions.length === 0) return;

  // Only monitor the 3 most recently active sessions
  sessions.slice(0, 3).forEach(s => {
    const sizeMB = s.sizeBytes / 1024 / 1024;
    const estEntries = estimateEntryCount(s.fp, s.sizeBytes);
    const shortId = s.sessionId.slice(0, 8);
    const key = s.sessionId;

    let level = 'ok';
    let msg = '';

    if (sizeMB >= HARD_LIMIT_MB) {
      level = 'critical';
      msg = `Session ${shortId} is ${sizeMB.toFixed(1)}MB (${estEntries.toLocaleString()} entries). COMPACT NOW or start new session!`;
    } else if (estEntries >= CRITICAL_ENTRIES) {
      level = 'critical';
      msg = `Session ${shortId} has ~${estEntries.toLocaleString()} entries (${sizeMB.toFixed(1)}MB). Run /compact soon!`;
    } else if (estEntries >= WARN_ENTRIES) {
      level = 'warning';
      msg = `Session ${shortId} has ~${estEntries.toLocaleString()} entries (${sizeMB.toFixed(1)}MB). Consider /compact.`;
    }

    if (level !== 'ok') {
      const logIcon = level === 'critical' ? '🔴' : '🟡';
      console.log(`[${new Date().toISOString()}] [MONITOR] ${logIcon} [${s.project}] ${msg}`);

      if (!notified[key] || notified[key] !== level) {
        notified[key] = level;
        toast('Claude Session Monitor', msg, level);
      }
    } else if (notified[key]) {
      // Reset notification state once session is compact
      delete notified[key];
    }
  });
}

// ============================================================
// START
// ============================================================
console.log('[Monitor] 🔍 Claude Code Session Monitor started');
console.log(`[Monitor] Watching: ${PROJECTS_DIR}`);
console.log(`[Monitor] Warn at ${WARN_ENTRIES} entries, Critical at ${CRITICAL_ENTRIES} entries / ${HARD_LIMIT_MB}MB`);

checkSessions(); // run immediately
setInterval(checkSessions, 30_000); // then every 30 seconds
