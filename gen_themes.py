# -*- coding: utf-8 -*-
"""生成 10 套主题的 CSS 变量块，写入 index.css。"""
import io
import re

p = 'apps/gui/src/index.css'
s = io.open(p, encoding='utf-8').read()

# 主题配色：bg, surface, surface2, surface3, border, borderStrong,
# text, text2, text3, brand, brandSoft, accent, danger,
# shadowSm/Md/Lg（明暗共用样式按主题微调）
THEMES = {
    # 默认：现有轻量现代
    'default-light': dict(
        color_scheme='light',
        bg='#f5f7fb', surface='#ffffff', s2='#f3f5f9', s3='#eaedf3',
        border='#e8ebf2', bstrong='#dce1ea', text='#1a2233', t2='#64708a', t3='#98a2b6',
        brand='#5b8def', bsoft='#eaf1ff', accent='#22b07d', danger='#e86161',
        shadow=(24, 39, 75, 0.04, 0.03, 0.07, 0.04, 0.14, 0.06),
    ),
    'default-dark': dict(
        color_scheme='dark',
        bg='#0f141b', surface='#181e27', s2='#1e2530', s3='#262e3b',
        border='#28313e', bstrong='#35404f', text='#e8eef7', t2='#9da9bd', t3='#6f7c91',
        brand='#6a9bf5', bsoft='#1e2e49', accent='#34d399', danger='#f07272',
        shadow=(0, 0, 0, 0.2, 0.14, 0.3, 0.2, 0.45, 0.3),
    ),
    # Monokai：Sublime 经典
    'monokai-light': dict(
        color_scheme='light',
        bg='#faf8f0', surface='#fffdf5', s2='#f3efe2', s3='#e9e3d2',
        border='#e6dfcb', bstrong='#d6cdb2', text='#272822', t2='#6c6755', t3='#a09a84',
        brand='#d67a24', bsoft='#fbecda', accent='#4b9a6a', danger='#e0486b',
        shadow=(59, 53, 32, 0.05, 0.03, 0.08, 0.05, 0.15, 0.06),
    ),
    'monokai-dark': dict(
        color_scheme='dark',
        bg='#1e1f1a', surface='#272822', s2='#32332d', s3='#3d3e37',
        border='#41423a', bstrong='#535448', text='#f8f8f2', t2='#c2c3b5', t3='#8b8c7d',
        brand='#a6e22e', bsoft='#2f3d22', accent='#66d9ef', danger='#f92672',
        shadow=(0, 0, 0, 0.22, 0.16, 0.32, 0.22, 0.48, 0.32),
    ),
    # Solarized：柔和护眼
    'solarized-light': dict(
        color_scheme='light',
        bg='#fdf6e3', surface='#fffbf0', s2='#f2ead5', s3='#e8dec4',
        border='#e5dcc4', bstrong='#d4c9ac', text='#073642', t2='#586e75', t3='#93a1a1',
        brand='#268bd2', bsoft='#dceefa', accent='#2aa198', danger='#dc322f',
        shadow=(90, 75, 32, 0.05, 0.03, 0.08, 0.05, 0.15, 0.06),
    ),
    'solarized-dark': dict(
        color_scheme='dark',
        bg='#002b36', surface='#073642', s2='#0d4655', s3='#145465',
        border='#1a586a', bstrong='#2a6d7e', text='#eee8d5', t2='#93a1a1', t3='#657b83',
        brand='#268bd2', bsoft='#0d4a66', accent='#2aa198', danger='#dc322f',
        shadow=(0, 0, 0, 0.22, 0.16, 0.32, 0.22, 0.48, 0.32),
    ),
    # Nord：北欧冷蓝灰
    'nord-light': dict(
        color_scheme='light',
        bg='#f5f7fa', surface='#ffffff', s2='#eceff4', s3='#e3e8f0',
        border='#e2e8f0', bstrong='#d0d9e6', text='#2e3440', t2='#4c566a', t3='#7b88a1',
        brand='#5e81ac', bsoft='#e3ecf7', accent='#88c0d0', danger='#bf616a',
        shadow=(46, 52, 64, 0.04, 0.03, 0.07, 0.04, 0.14, 0.06),
    ),
    'nord-dark': dict(
        color_scheme='dark',
        bg='#2e3440', surface='#3b4252', s2='#434c5e', s3='#4c566a',
        border='#4c566a', bstrong='#5e697e', text='#eceff4', t2='#d8dee9', t3='#a9b4c4',
        brand='#88c0d0', bsoft='#35566b', accent='#a3be8c', danger='#bf616a',
        shadow=(0, 0, 0, 0.22, 0.16, 0.32, 0.22, 0.48, 0.32),
    ),
    # Sepia：纸张暖色
    'sepia-light': dict(
        color_scheme='light',
        bg='#f4efe4', surface='#fffaf0', s2='#ece5d6', s3='#e0d7c3',
        border='#e2d9c6', bstrong='#d0c5ac', text='#3d342b', t2='#6f6254', t3='#9b8d7c',
        brand='#a06d3c', bsoft='#f3e4d1', accent='#7a8b5a', danger='#b4654a',
        shadow=(74, 58, 32, 0.05, 0.03, 0.08, 0.05, 0.15, 0.06),
    ),
    'sepia-dark': dict(
        color_scheme='dark',
        bg='#221d18', surface='#2d2620', s2='#382f27', s3='#44382e',
        border='#463a2f', bstrong='#5a4b3d', text='#e8dfd2', t2='#b8ab99', t3='#8a7c6b',
        brand='#c9a227', bsoft='#4a3d1e', accent='#a3b18a', danger='#c97a65',
        shadow=(0, 0, 0, 0.22, 0.16, 0.32, 0.22, 0.48, 0.32),
    ),
}

# 代码高亮 token 色：依据主题风格
CODE = {
    'default': ('#24292e', '#6a737d', '#d73a49', '#032f62', '#6f42c1', '#005cc5'),
    'monokai': ('#f8f8f2', '#75715e', '#f92672', '#e6db74', '#ae81ff', '#66d9ef'),
    'solarized': ('#586e75', '#93a1a1', '#dc322f', '#2aa198', '#859900', '#268bd2'),
    'nord': ('#d8dee9', '#616e88', '#bf616a', '#a3be8c', '#b48ead', '#88c0d0'),
    'sepia': ('#3d342b', '#9b8d7c', '#b4654a', '#7a8b5a', '#8a6d9b', '#a06d3c'),
}
# code 字段：text, comment, keyword, string, function, number

blocks = []
for tid, v in THEMES.items():
    fam = tid.split('-')[0]
    ct, cc, ck, cs, cf, cn = CODE[fam]
    sh = v['shadow']
    lines = [
        f'[data-theme="{tid}"] {{',
        f"  color-scheme: {v['color_scheme']};",
        f"  --bg: {v['bg']};",
        f"  --surface: {v['surface']};",
        f"  --surface-2: {v['s2']};",
        f"  --surface-3: {v['s3']};",
        f"  --border: {v['border']};",
        f"  --border-strong: {v['bstrong']};",
        f"  --text: {v['text']};",
        f"  --text-2: {v['t2']};",
        f"  --text-3: {v['t3']};",
        f"  --brand: {v['brand']};",
        f"  --brand-soft: {v['bsoft']};",
        f"  --accent: {v['accent']};",
        f"  --danger: {v['danger']};",
        f"  --shadow-sm: 0 1px 2px rgba({sh[0]}, {sh[1]}, {sh[2]}, {sh[3]}), 0 2px 8px rgba({sh[0]}, {sh[1]}, {sh[2]}, {sh[4]});",
        f"  --shadow-md: 0 4px 16px rgba({sh[0]}, {sh[1]}, {sh[2]}, {sh[5]}), 0 1px 3px rgba({sh[0]}, {sh[1]}, {sh[2]}, {sh[6]});",
        f"  --shadow-lg: 0 12px 40px rgba({sh[0]}, {sh[1]}, {sh[2]}, {sh[7]}), 0 2px 8px rgba({sh[0]}, {sh[1]}, {sh[2]}, {sh[8]});",
        f"  --code-text: {ct};",
        f"  --code-comment: {cc};",
        f"  --code-keyword: {ck};",
        f"  --code-string: {cs};",
        f"  --code-function: {cf};",
        f"  --code-number: {cn};",
        '}',
    ]
    blocks.append('\n'.join(lines))

theme_css = '/* ===== 主题体系：5 套风格 × 明暗（由 data-theme 切换） ===== */\n' + '\n\n'.join(blocks)

# 替换现有 :root 与 .dark 块，保留 default-light 作为 :root 基线（无 data-theme 时）
start = s.index(':root {')
end = s.index('\n\nhtml,')
new_head = ':root {\n  color-scheme: light;\n' + '\n'.join(
    l for l in blocks[0].splitlines()[2:-1]
) + '\n}\n\n' + theme_css
s = s[:start] + new_head + s[end:]

# 追加代码高亮覆盖（Prism）
prism_css = '''
/* ===== 代码高亮：token 颜色由主题变量驱动 ===== */
code[class*="language-"],
pre[class*="language-"] {
  color: var(--code-text, var(--text));
  background: none;
  text-shadow: none;
}
.token.comment,
.token.prolog,
.token.doctype,
.token.cdata { color: var(--code-comment, var(--text-3)); }
.token.punctuation { color: var(--code-comment, var(--text-3)); }
.token.keyword,
.token.atrule,
.token.important { color: var(--code-keyword, var(--brand)); }
.token.string,
.token.char,
.token.attr-value,
.token.inserted { color: var(--code-string, var(--accent)); }
.token.function,
.token.class-name,
.token.builtin { color: var(--code-function, var(--brand)); }
.token.number,
.token.boolean,
.token.constant,
.token.symbol { color: var(--code-number, var(--danger)); }
.token.property,
.token.tag,
.token.attr-name,
.token.deleted { color: var(--code-keyword, var(--brand)); }
.token.operator,
.token.entity,
.token.url { color: var(--code-text, var(--text)); }
'''
s = s.rstrip() + '\n' + prism_css

# 主题切换过渡
transition_css = '''
/* 主题切换时平滑过渡 */
html, body, #root {
  transition: background-color 160ms ease, color 160ms ease;
}
'''
s = s.rstrip() + '\n' + transition_css

io.open(p, 'w', encoding='utf-8', newline='').write(s)
print('generated', len(THEMES), 'themes into', p)
