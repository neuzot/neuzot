// Only collect adjacent, rendered text in the same block. A field or another
// block ends the excerpt; never serialize the page, URL, title or form values.
const privateField = 'input,textarea,select,[contenteditable]:not([contenteditable=false]),[role=textbox i],[role=searchbox i],[data-sensitive],[aria-hidden=true i],[hidden],[inert],script,style,noscript,template';
const blockSelector = 'p,li,pre,blockquote,td,th,figcaption,h1,h2,h3,h4,h5,h6,dt,dd,div,section,article';
const contextLimit = 120;

function hidden(el, css = el.ownerDocument.defaultView.getComputedStyle(el)) {
  // A range can start inside an invisible ancestor. Check inherited opacity
  // too, not just the immediate text container's computed style.
  return css.visibility !== "visible" || css.display === "none" ||
    css.opacity === "0" || css.contentVisibility === "hidden" || css.fontSize === "0px" ||
    (css.webkitTextSecurity && css.webkitTextSecurity !== "none") ||
    (css.display !== "contents" &&
      !el.checkVisibility({checkOpacity: true, checkVisibilityCSS: true}));
}

// Walk only the selected nodes. A small selection near the end of a large
// document should not scan every unrelated form field on the page.
function readableRange(range) {
  const root = range.commonAncestorContainer;
  if (!root.ownerDocument) return false;
  const start = range.startContainer;
  for (let el = start.nodeType === 1 ? start : start.parentElement; el; el = el.parentElement) {
    if (el.matches(privateField) || hidden(el)) return false;
  }
  if (root.nodeType === 3) return true;
  const walker = root.ownerDocument.createTreeWalker(root);
  walker.currentNode = start;
  let node = start.nodeType === 1 ? start.childNodes[range.startOffset] : null;
  if (node) walker.currentNode = node;
  else if (start.nodeType === 1) {
    // At the end of a container the selection continues outside it.
    while (walker.currentNode !== root && !walker.nextSibling()) walker.parentNode();
    if (walker.currentNode === root) return true;
    node = walker.currentNode;
  } else node = walker.nextNode();
  let count = 0;
  while (node && range.intersectsNode(node)) {
    if (++count > 4096) return false;
    if (node.nodeType === 1 && (node.matches(privateField) || hidden(node))) return false;
    node = walker.nextNode();
  }
  return true;
}

function surrounding(doc, range, el, word) {
  let block = el;
  while (block.parentElement && !block.matches(blockSelector) &&
         ["inline","contents"].includes(doc.defaultView.getComputedStyle(block).display)) {
    block = block.parentElement;
  }
  if (block === doc.body) block = el;
  if (!block.contains(range.commonAncestorContainer) || block === doc.body || block === doc.documentElement) return;
  function read(node, offset, backward) {
    const parts = [];
    let left = word ? contextLimit * 2 : contextLimit;
    const take = raw => {
      const chars = Array.from(backward ? raw.slice(-2*left) : raw.slice(0, 2*left));
      const chunk = backward ? chars.slice(-left) : chars.slice(0,left);
      left -= chunk.length;
      parts.push(chunk.join(""));
    };
    if (node.nodeType === 3) {
      take(backward ? node.data.slice(Math.max(0,offset-2*left),offset) : node.data.slice(offset,offset+2*left));
    }
    let next = node.nodeType === 1 ? node.childNodes[offset - (backward ? 1 : 0)] : null;
    for (let steps=0; steps<48 && left; steps++) {
      if (!next) {
        if (node === block) break;
        next = backward ? node.previousSibling : node.nextSibling;
        if (!next) { node = node.parentNode; continue; }
      }
      node = next;
      next = null;
      if (node.nodeType === 3) {
        take(node.data);
      } else if (node.nodeType === 1) {
        if (node.matches(privateField + ',' + blockSelector + ',iframe,button,br')) break;
        const css = doc.defaultView.getComputedStyle(node);
        if (!["inline", "contents"].includes(css.display) || hidden(node,css)) break;
        next = backward ? node.lastChild : node.firstChild;
      }
    }
    return (backward ? parts.reverse() : parts).join("");
  }
  let before = read(range.startContainer,range.startOffset,true);
  let after = read(range.endContainer,range.endOffset,false);
  if (word && (range.startOffset === 0 || range.endOffset === range.endContainer.length)) {
    // Syntax highlighting and emphasis may split a word between inline nodes.
    // Preserve intervening spaces until the word boundaries are established.
    const combined = before + word.text + after;
    const part = new Intl.Segmenter(undefined,{granularity:"word"}).segment(combined).containing(before.length);
    if (part?.isWordLike && part.segment.length > word.text.length) {
      before = combined.slice(0,part.index);
      after = combined.slice(part.index+part.segment.length);
      word.text = part.segment;
    }
  }
  before = Array.from(before).slice(-contextLimit).join("").replace(/\s+/gu," ").trim();
  after = Array.from(after).slice(0,contextLimit).join("").replace(/\s+/gu," ").trim();
  if (before || after) return {before,after};
}

// The caller supplies viewport CSS pixels. Never expand to a nearby character.
function extractAt(doc, unit, x, y, depth = 0) {
  const error = Err => ({Err});
  const deny = el => el?.closest(privateField);
  const ok = (text, el, bounds, range) => {
    if (deny(el) || hidden(el)) return error("forbidden");
    if (!text?.trim()) return error("no_target");
    const link = el.closest("a[href]");
    const code = el.closest("code,pre");
    const semantic = el.closest("h1,h2,h3,h4,h5,h6,td,th,li,blockquote,p");
    const metadata = {role: code ? "code" : link ? "link" : semantic?.localName || el.localName};
    const content = {source:"browser", text, metadata};
    if (range) metadata.context = surrounding(doc,range,el,unit === "word" ? content : null);
    const language = el.closest("[lang]")?.lang;
    if (language) metadata.language = language;
    if (code) metadata.code_language = (el.closest("code[class*=language-],pre[class*=language-]")?.className || "").match(/(?:^|\s)language-([\w+-]+)/)?.[1];
    if (link && /^https?:$/.test(link.protocol)) metadata.url = link.href;
    if (bounds) metadata.bounds = bounds;
    return {Ok:content};
  };
  if (depth > 8) return error("unsupported");
  const selection = unit === "selection";
  const el = selection ? doc.activeElement : doc.elementFromPoint(x, y);
  if (!el) return error("no_target");
  if (deny(el) || hidden(el)) return error("forbidden");
  if (el.localName === "iframe") {
    if (!el.contentDocument || doc.defaultView.getComputedStyle(el).transform !== "none") return error("unsupported");
    const rect = el.getBoundingClientRect();
    const dx = rect.left + el.clientLeft, dy = rect.top + el.clientTop;
    const result = extractAt(el.contentDocument, unit, x-dx, y-dy, depth+1);
    const b = result.Ok?.metadata.bounds;
    if (b) { b.x += dx; b.y += dy; }
    return result;
  }
  if (selection) {
    const s = doc.getSelection();
    if (!s || s.rangeCount !== 1 || s.isCollapsed) return error("no_target");
    const range = s.getRangeAt(0);
    if (!readableRange(range)) return error("forbidden");
    const root = range.commonAncestorContainer;
    const owner = root.nodeType === 1 ? root : root.parentElement;
    return ok(s.toString(), owner, undefined, range);
  }
  const caret = doc.caretPositionFromPoint?.(x,y) || doc.caretRangeFromPoint?.(x,y);
  const node = caret?.offsetNode || caret?.startContainer;
  const offset = caret?.offset ?? caret?.startOffset;
  if (node?.nodeType !== 3 || !el.contains(node)) return error("no_target");
  if (deny(node.parentElement)) return error("forbidden");
  const chars = new Intl.Segmenter(undefined,{granularity:"grapheme"}).segment(node.data);
  const range = doc.createRange();
  for (const index of [offset,offset-1]) {
    const g = chars.containing(index);
    if (!g?.segment.trim()) continue;
    range.setStart(node,g.index);
    range.setEnd(node,g.index+g.segment.length);
    const hit = [...range.getClientRects()].find(r=>r.left<=x && x<r.right && r.top<=y && y<r.bottom);
    if (!hit) continue;
    let text;
    if (unit === "paragraph") {
      const block = el.closest("p,li,pre,blockquote,td,th,figcaption") || el;
      range.selectNodeContents(block);
      if (!readableRange(range)) return error("forbidden");
      text = block.innerText;
    } else {
      const part = new Intl.Segmenter(undefined,{granularity:unit}).segment(node.data).containing(g.index);
      if (unit === "word" && !part.isWordLike) return error("no_target");
      text = part.segment;
      range.setStart(node,part.index);
      range.setEnd(node,part.index + text.length);
    }
    return ok(text, node.parentElement, {x:hit.left,y:hit.top,width:hit.width,height:hit.height}, unit === "paragraph" ? null : range);
  }
  return error("no_target");
}

globalThis.chrome?.runtime?.onMessage.addListener(({unit,target,zoom},sender,respond)=>{
  if (unit === "selection") return respond(extractAt(document,unit,0,0));
  const {global,local} = target.pointer;
  const x = local.x/zoom, y = (local.y-outerHeight)/zoom + innerHeight;
  const el = document.elementFromPoint(x,y);
  if (!el?.matches(":hover")) return respond({Err:"no_target"});
  const result = extractAt(document,unit,x,y);
  const b = result.Ok?.metadata.bounds;
  if (b) Object.assign(b,{x:global.x+(b.x-x)*zoom,y:global.y+(b.y-y)*zoom,width:b.width*zoom,height:b.height*zoom});
  respond(result);
});
