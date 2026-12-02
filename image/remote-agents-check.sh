# Read-only: are the odd OpenCode titles (Ã§ etc.) stored that way in the database? Prints only the hex of
# the first 12 bytes of the matching prompts, never the text.
sqlite3 -readonly ~/.local/share/opencode/opencode.db "select hex(substr(cast(json_extract(data,'\$.text') as blob),1,12)) from part where json_extract(data,'\$.type')='text' and json_extract(data,'\$.text') like 'Sadece %komutu%' limit 3;"
