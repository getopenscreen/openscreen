#!/bin/bash
# credit.sh <on|off> [close] : opens the Export dialog, sets the Made with OpenScreen switch, closes the dialog if asked
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
e() { ./c.sh cdp.mjs eval editor "$1" 2>/dev/null | tail -1; }
T="document.querySelector('button[aria-label*=\"Made with OpenScreen\"]')"
[ "$(e "!!$T")" = true ] || { e "[...document.querySelectorAll('button')].find(b=>(b.textContent||'').trim()==='Export').click()" >/dev/null; sleep 3; }
want=$([ "$1" = on ] && echo true || echo false)
[ "$(e "!!$T")" = true ] || { echo credit=absent; exit 0; }
[ "$(e "$T.getAttribute('aria-pressed')")" = "\"$want\"" ] || e "$T.click()" >/dev/null
sleep 1; echo "credit=$(e "$T.getAttribute('aria-pressed')")"
if [ "$2" = close ]; then
  e "document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));document.activeElement?.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}))" >/dev/null; sleep 2
  echo "dialog-open=$(e "!!$T")"
fi
