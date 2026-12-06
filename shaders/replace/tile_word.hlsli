// tile_word.hlsli: the word of a 16 x 16 screen tile in the title's lists of tiles by class (table 0 +0x780's
// typed buffer), which CS_WriteRasterClassificationResults (b8f3f7979d6bbc50) writes and the tiled programs
// read (the directional shadow's traces and cascades, the RT shadows' tiled forms: the replacements that
// include this file).
//
// The console's word is x | y << 8 | class word << 16, x and y in tiles, 8 bits each: its widest scene is
// 3840 pixels, 240 tiles.
#ifndef TILE_WORD_HLSLI
#define TILE_WORD_HLSLI

#define TILE_WORD_X(w) ((w) & 0xffu)
#define TILE_WORD_Y(w) (((w) >> 8u) & 0xffu)
#define TILE_WORD_XY(x, y) ((x) | ((y) << 8u))

#endif
