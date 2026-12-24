# Writes the assembly of g++ -O2 code all of whose variables name one location
# list, which places a variable at another frame offset for each address.
# long_list.py FUNCTIONS VARIABLES ENTRIES OUT.s
import re, subprocess, sys

functions, variables, entries = map(int, sys.argv[1:4])
source = 'extern "C" int g(int);\n'
for f in range(functions):
    body = ''.join(f'int v{i} = g(r + {i}); r += v{i}; g(v{i}); ' for i in range(variables))
    source += f'extern "C" int f{f}(int a) {{ int r = 0; {body}return r; }}\n'
flags = '-x c++ -O2 -fno-ipa-icf -g -gdwarf-4 -fPIC -fdebug-prefix-map'.split()
flags[-1] += f'={subprocess.os.getcwd()}=/src'
text = subprocess.run(['g++', *flags, '-S', '-o', '-', '-'],
                      input=source, capture_output=True, text=True, check=True).stdout
start = text.index('.section\t.debug_loc,')
head, lists = text[:start], text[start:]
head = re.sub(r'\.LLST\d+', '.LONG', head)
section, lists = lists.split('\n', 1)
long = '.LONG:\n'
for k in range(1, entries + 1):
    # DW_OP_fbreg, and the offset in two bytes of SLEB128.
    offset = -8 * k - 64
    long += f'\t.quad {k}, {k + 1}\n\t.value 3\n'
    long += f'\t.byte 0x91, {offset & 0x7f | 0x80}, {offset >> 7 & 0x7f}\n'
long += '\t.quad 0, 0\n'
open(sys.argv[4], 'w').write(f'{head}{section}\n{long}{lists}')
