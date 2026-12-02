# Content shown inside the os-term dev build during tests (run with: os-term-dev -e bash /tmp/remote-term-demo.sh).
printf '\e[1mos-term dev test\e[0m  \e[2mdim\e[0m \e[3mitalic\e[0m \e[4munderline\e[0m \e[9mstrike\e[0m \e[7minverse\e[0m\n'
for i in 0 1 2 3 4 5 6 7; do printf '\e[4%dm  \e[0m' $i; done; printf '  '
for i in 0 1 2 3 4 5 6 7; do printf '\e[3%dm%d\e[0m' $i $i; done; printf '\n'
echo 'ruler    |0123456789|0123456789|0123456789|'
echo 'cjk      |漢字かなカナ|0123456789|  <- bars must line up'
echo 'emoji    |🙂🚀✅ab|0123456789|'
echo 'mixed    |a漢b字c|abc|0123456789|'
echo 'box      |├──┤│█▓░|0123456789|'
echo 'url      see https://example.com/path?q=1 and (http://foo.bar/x).'
seq 1 200 | sed 's/^/scrollback line /' > /dev/null
printf '\a'
case "$1" in
  beam) printf '\e[6 q';;
  underline) printf '\e[4 q';;
  *) printf '\e[2 q';;
esac
printf 'prompt> '
sleep "${2:-30}"
