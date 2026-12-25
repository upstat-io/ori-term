" The editor's side of the extension `navigate` of ori-term, for vim 8.2 and neovim.
" Ctrl with H, J, K and L goes to the next split, and from the last one to the next pane.
if exists('g:loaded_navigate') || !has('patch-8.2.0258') && !has('nvim')
  finish
endif
let g:loaded_navigate = 1

function! s:tell(text) abort
  if has('nvim')
    call chansend(v:stderr, a:text)
  else
    call echoraw(a:text)
  endif
endfunction

" MQ== is 1. The terminal then leaves these keys to the editor.
function! s:here() abort
  call s:tell("\e]1337;SetUserVar=editor=MQ==\x07")
endfunction

function! s:gone() abort
  call s:tell("\e]1337;SetUserVar=editor=\x07")
endfunction

function! s:go(key, side) abort
  let before = winnr()
  " The window for command lines cannot be left.
  silent! execute 'wincmd' a:key
  if winnr() == before
    call s:tell("\e_navigate;" . a:side . "\e\\")
  endif
endfunction

augroup navigate
  autocmd!
  autocmd VimEnter * call s:here()
  autocmd VimLeave * call s:gone()
  if exists('##VimSuspend')
    autocmd VimSuspend * call s:gone()
    autocmd VimResume * call s:here()
  endif
  if exists('##UIEnter')
    autocmd UIEnter * call s:here()
  endif
augroup END

nnoremap <silent> <Plug>(navigate-left) :<C-u>call <SID>go('h', 'left')<CR>
nnoremap <silent> <Plug>(navigate-down) :<C-u>call <SID>go('j', 'down')<CR>
nnoremap <silent> <Plug>(navigate-up) :<C-u>call <SID>go('k', 'up')<CR>
nnoremap <silent> <Plug>(navigate-right) :<C-u>call <SID>go('l', 'right')<CR>
if !get(g:, 'navigate_no_keys', 0)
  nmap <C-h> <Plug>(navigate-left)
  nmap <C-j> <Plug>(navigate-down)
  nmap <C-k> <Plug>(navigate-up)
  nmap <C-l> <Plug>(navigate-right)
endif
