const port = chrome.runtime.connectNative("org.neuzot.extractor");
port.onMessage.addListener(async ({id,unit,target,context_version})=>{
  let result = {Err:"unsupported"};
  try {
    const windows = await chrome.windows.getAll({windowTypes:["normal"]});
    if (windows.length === 1) {
      const [tab] = await chrome.tabs.query({active:true, windowId:windows[0].id});
      const zoom = await chrome.tabs.getZoom(tab.id);
      const reply = await chrome.tabs.sendMessage(tab.id,{unit,target,zoom},{frameId:0});
      const [current] = await chrome.tabs.query({active:true,windowId:windows[0].id});
      result = current?.id === tab.id && await chrome.tabs.getZoom(tab.id) === zoom ? reply : {Err:"stale"};
    }
  } catch { /* Restricted browser pages have no content script. */ }
  // Older extractor builds deny unknown metadata fields.
  if (context_version !== 1 && result?.Ok?.metadata) delete result.Ok.metadata.context;
  port.postMessage({id,result});
});
