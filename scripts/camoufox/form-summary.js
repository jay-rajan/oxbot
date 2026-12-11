function () {
  const el0 = this;
  const root = el0.form || el0.closest('form, [role="form"], [role="dialog"], dialog, fieldset, main') || document.body;
  const tidy = (t, n) => String(t || '').replace(/\s+/g, ' ').trim().slice(0, n);
  const byId = (id) => id && el0.getRootNode().getElementById ? el0.getRootNode().getElementById(id) : document.getElementById(id);
  const labelledBy = (el) => (el.getAttribute('aria-labelledby') || '').split(/\s+/).map((id) => byId(id)?.innerText).filter(Boolean).join(' ');
  const near = (el) => {
    for (let p = el, i = 0; p && i < 3; p = p.parentElement, i++) {
      const prev = p.previousElementSibling;
      if (prev && tidy(prev.innerText, 60)) return tidy(prev.innerText, 60);
    }
    return '';
  };
  const labelOf = (el) => tidy((el.labels && el.labels[0] && el.labels[0].innerText) || labelledBy(el) || el.getAttribute('aria-label') || el.placeholder || el.title, 50) || near(el) || tidy(el.name, 40);
  const shown = (el) => { const r = el.getBoundingClientRect(); const st = getComputedStyle(el); return r.width > 2 && r.height > 2 && st.visibility !== 'hidden' && st.display !== 'none'; };
  const secret = (el, label) => (el.type || '').toLowerCase() === 'password' || el.dataset.oxbotSecret || /one-time-code|cc-csc|cc-number|current-password|new-password/.test(el.autocomplete || '') ||
    /password|passcode|\bpin\b|cvv|cvc|security code|one.?time|verification code|\bsin\b|\bssn\b|social insurance|social security/i.test(label + ' ' + (el.name || ''));
  // Account and card numbers (9 digits or more), not dates or amounts.
  const mask = (v) => v.replace(/\d[\d \-]{7,}\d/g, (m) => { const d = m.replace(/\D/g, ''); return d.length >= 9 ? '••••' + d.slice(-4) : m; });
  const out = [];
  const radios = new Set();
  for (const el of root.querySelectorAll('input, select, textarea, [role="combobox"], [role="textbox"], [contenteditable="true"]')) {
    if (out.length >= 20) break;
    const type = (el.tagName === 'INPUT' ? el.getAttribute('type') || 'text' : el.tagName.toLowerCase()).toLowerCase();
    if (['hidden', 'submit', 'button', 'reset', 'image', 'search'].includes(type)) continue;
    const label = labelOf(el);
    let value = '';
    if (type === 'checkbox') {
      if (!el.checked) continue;
      value = 'Yes';
    } else if (type === 'radio') {
      if (!el.checked || radios.has(el.name)) continue;
      radios.add(el.name);
      const group = el.closest('fieldset')?.querySelector('legend')?.innerText || el.closest('[role="radiogroup"]')?.getAttribute('aria-label') || '';
      out.push({ label: tidy(group, 50) || label, value: tidy(label, 80) });
      continue;
    } else if (type === 'file') {
      value = [...(el.files || [])].map((f) => f.name).join(', ');
    } else if (el.tagName === 'SELECT') {
      value = [...el.selectedOptions].map((o) => o.text).join(', ');
    } else {
      if (!shown(el)) continue;
      value = el.value ?? el.innerText ?? '';
    }
    value = tidy(value, 120);
    if (!value) continue;
    out.push({ label: label || 'Box', value: secret(el, label) ? '(hidden)' : mask(value) });
  }
  return out;
}
