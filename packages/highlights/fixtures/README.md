# What the lexers should say

`colours.txt` holds a text for each language that has a lexer and three for `auto`. After each line of a text, which starts with `|`, come its spans as the original of the lexers gives them: where it starts in the line, how many bytes it has, and the number of the token in `src/token.blood`. The texts are words and signs put together at random, so that many rules of every lexer have something to say. Those for `auto` are written by hand.
