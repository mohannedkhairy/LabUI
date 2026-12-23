// Turn Markdown into HTML that is safe to insert into a page. AI answers, web
// results and imported notes are untrusted: they may carry scripts, forms, or
// images whose address leaks text to another site.
(() => {
  const options = {
    USE_PROFILES: { html: true, mathMl: true, svg: true, svgFilters: false },
    ADD_ATTR: ['target'],
    // "mention:" links become chips that open the owner's own records.
    ALLOWED_URI_REGEXP: /^(?:(?:https?|mailto|tel|mention|blob):|[^a-z]|[a-z+.\-]+(?:[^a-z+.\-:]|$))/i,
    FORBID_TAGS: ['style', 'form', 'button', 'textarea', 'select', 'option', 'iframe', 'video', 'audio', 'use', 'image'],
    FORBID_ATTR: ['srcset', 'ping'],
  };

  // Models often write \( … \) and \[ … \]; the KaTeX extension reads $ … $.
  // An unfinished pair stays literal until the rest of a stream arrives.
  window.normalizeMath = md => String(md ?? '')
    .replace(/\\\[([\s\S]+?)\\\]/g, (_, x) => '$$' + x + '$$')
    .replace(/\\\(([\s\S]+?)\\\)/g, (_, x) => '$' + x + '$');

  const escape = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const local = url => /^(\/(?!\/)|data:image\/(png|jpe?g|gif|webp);|blob:)/i.test(url || '');

  if (window.DOMPurify) {
    DOMPurify.addHook('afterSanitizeAttributes', node => {
      if (node.nodeName === 'IMG' && !local(node.getAttribute('src'))) {
        const url = node.getAttribute('src') || '';
        const link = document.createElement('a');
        link.textContent = 'Image: ' + (node.getAttribute('alt') || url || 'unavailable');
        if (/^https?:\/\//i.test(url)) { link.href = url; link.target = '_blank'; link.rel = 'noopener noreferrer'; }
        node.replaceWith(link);
      } else if (node.nodeName === 'A' && /^https?:\/\//i.test(node.getAttribute('href') || '')) {
        node.setAttribute('target', '_blank');
        node.setAttribute('rel', 'noopener noreferrer');
      } else if (node.nodeName === 'INPUT') {
        if (node.getAttribute('type') === 'checkbox') node.setAttribute('disabled', ''); else node.remove();
      }
    });
  }
  if (window.marked) {
    marked.use({ gfm: true });
    if (window.markedKatex) marked.use(markedKatex({ throwOnError: false, nonStandard: true }));
  }

  window.sanitizeHtml = html => window.DOMPurify ? DOMPurify.sanitize(html, options) : escape(html);
  window.renderMarkdown = (md, { breaks = true } = {}) => {
    if (!window.marked || !window.DOMPurify) return '<pre>' + escape(md) + '</pre>';
    try { return sanitizeHtml(marked.parse(normalizeMath(md), { breaks })); } catch { return '<pre>' + escape(md) + '</pre>'; }
  };
})();
