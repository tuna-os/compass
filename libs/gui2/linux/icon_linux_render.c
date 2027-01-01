#define _GNU_SOURCE
#include "gui2_linux.h"
#include "icon_linux_internal.h"
#include "icon_linux_rsvg.h"
#include "icon_linux_xpm.h"
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

#define ICON_MAX_PNG_DIM 4096u

void sb_icon_cairo_rrect(cairo_t *cr, double x, double y, double w, double h, double r) {
    double pi = 3.141592653589793;
    if (r > w * 0.5) r = w * 0.5;
    if (r > h * 0.5) r = h * 0.5;
    cairo_new_sub_path(cr);
    cairo_arc(cr, x + w - r, y + r, r, -pi * 0.5, 0.0);
    cairo_arc(cr, x + w - r, y + h - r, r, 0.0, pi * 0.5);
    cairo_arc(cr, x + r, y + h - r, r, pi * 0.5, pi);
    cairo_arc(cr, x + r, y + r, r, pi, pi * 1.5);
    cairo_close_path(cr);
}

static bool sym_eq(const char *s, const char *lit) { return strcmp(s, lit) == 0; }
static bool sym_has(const char *s, const char *sub) { return strstr(s, sub) != NULL; }

// Draw crisp 24x24 Apple-SF-style monochrome vector icons with anti-aliased Cairo strokes (white alpha mask).
void sb_icon_draw_sf_symbol(cairo_t *cr, const char *name, uint32_t px_w, uint32_t px_h, uint8_t weight) {
    double sc = fmin((double)px_w, (double)px_h) / 24.0;
    double ox = ((double)px_w - 24.0 * sc) * 0.5;
    double oy = ((double)px_h - 24.0 * sc) * 0.5;
    cairo_translate(cr, ox, oy);
    cairo_scale(cr, sc, sc);
    cairo_set_source_rgba(cr, 1.0, 1.0, 1.0, 1.0);
    double sw = (weight >= 2u) ? 2.15 : ((weight == 1u) ? 1.85 : 1.65);
    cairo_set_line_width(cr, sw);
    cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND);
    cairo_set_line_join(cr, CAIRO_LINE_JOIN_ROUND);
    double pi = 3.141592653589793;

    if (sym_eq(name, "switchblade.mark")) {
        // Compass's mark: a ring with a needle, north filled and south outlined.
        cairo_save(cr);
        cairo_set_line_width(cr, 1.8);
        cairo_arc(cr, 12.0, 12.0, 9.6, 0.0, 2.0 * pi);
        cairo_stroke(cr);
        cairo_move_to(cr, 12.0, 4.6); cairo_line_to(cr, 14.6, 12.0); cairo_line_to(cr, 9.4, 12.0);
        cairo_close_path(cr);
        cairo_fill(cr);
        cairo_set_line_width(cr, 1.1);
        cairo_move_to(cr, 9.4, 12.0); cairo_line_to(cr, 12.0, 19.4); cairo_line_to(cr, 14.6, 12.0);
        cairo_stroke(cr);
        cairo_restore(cr);
    } else if (sym_eq(name, "chevron.left")) {
        cairo_move_to(cr, 15.0, 5.5); cairo_line_to(cr, 8.5, 12.0); cairo_line_to(cr, 15.0, 18.5);
        cairo_stroke(cr);
    } else if (sym_eq(name, "chevron.right")) {
        cairo_move_to(cr, 9.0, 5.5); cairo_line_to(cr, 15.5, 12.0); cairo_line_to(cr, 9.0, 18.5);
        cairo_stroke(cr);
    } else if (sym_eq(name, "chevron.left.forwardslash.chevron.right")) {
        // Crisp </> code icon!
        cairo_move_to(cr, 7.2, 8.0); cairo_line_to(cr, 3.0, 12.0); cairo_line_to(cr, 7.2, 16.0);
        cairo_move_to(cr, 16.8, 8.0); cairo_line_to(cr, 21.0, 12.0); cairo_line_to(cr, 16.8, 16.0);
        cairo_move_to(cr, 13.8, 6.2); cairo_line_to(cr, 10.2, 17.8);
        cairo_stroke(cr);
    } else if (sym_eq(name, "bookmark") || sym_eq(name, "bookmark.fill")) {
        cairo_move_to(cr, 6.5, 4.0); cairo_line_to(cr, 17.5, 4.0);
        cairo_line_to(cr, 17.5, 20.0); cairo_line_to(cr, 12.0, 15.8);
        cairo_line_to(cr, 6.5, 20.0); cairo_close_path(cr);
        if (sym_has(name, "fill")) cairo_fill(cr); else cairo_stroke(cr);
    } else if (sym_eq(name, "link") || sym_eq(name, "link.badge.plus")) {
        cairo_save(cr);
        cairo_translate(cr, 12.0, 12.0); cairo_rotate(cr, -pi * 0.25); cairo_translate(cr, -12.0, -12.0);
        sb_icon_cairo_rrect(cr, 4.0, 9.0, 9.5, 6.0, 3.0); cairo_stroke(cr);
        sb_icon_cairo_rrect(cr, 10.5, 9.0, 9.5, 6.0, 3.0); cairo_stroke(cr);
        cairo_restore(cr);
    } else if (sym_eq(name, "mic") || sym_has(name, "mic.")) {
        sb_icon_cairo_rrect(cr, 9.0, 3.0, 6.0, 11.0, 3.0);
        if (sym_has(name, "fill")) cairo_fill(cr); else cairo_stroke(cr);
        cairo_arc(cr, 12.0, 10.5, 5.8, 0.0, pi); cairo_stroke(cr);
        cairo_move_to(cr, 12.0, 16.3); cairo_line_to(cr, 12.0, 20.0);
        cairo_move_to(cr, 8.8, 20.5); cairo_line_to(cr, 15.2, 20.5);
        cairo_stroke(cr);
        if (sym_has(name, "slash")) {
            cairo_move_to(cr, 4.5, 4.5); cairo_line_to(cr, 19.5, 19.5); cairo_stroke(cr);
        }
    } else if (sym_has(name, "airpods")) {
        // Two earbuds: round heads with stems pointing down.
        cairo_arc(cr, 7.4, 7.6, 3.2, 0, 2.0 * pi); cairo_fill(cr);
        cairo_arc(cr, 16.6, 7.6, 3.2, 0, 2.0 * pi); cairo_fill(cr);
        sb_icon_cairo_rrect(cr, 8.1, 8.0, 2.6, 12.0, 1.3); cairo_fill(cr);
        sb_icon_cairo_rrect(cr, 13.3, 8.0, 2.6, 12.0, 1.3); cairo_fill(cr);
    } else if (sym_has(name, "headphones")) {
        cairo_arc(cr, 12.0, 13.0, 8.0, pi, 2.0 * pi); cairo_stroke(cr);
        sb_icon_cairo_rrect(cr, 3.0, 13.0, 4.5, 7.5, 1.8); cairo_fill(cr);
        sb_icon_cairo_rrect(cr, 16.5, 13.0, 4.5, 7.5, 1.8); cairo_fill(cr);
    } else if (sym_eq(name, "display")) {
        sb_icon_cairo_rrect(cr, 3.0, 4.5, 18.0, 12.0, 2.0); cairo_stroke(cr);
        cairo_move_to(cr, 12.0, 16.5); cairo_line_to(cr, 12.0, 19.5);
        cairo_move_to(cr, 8.0, 20.0); cairo_line_to(cr, 16.0, 20.0);
        cairo_stroke(cr);
    } else if (sym_has(name, "airplayaudio")) {
        cairo_arc(cr, 12.0, 11.0, 7.5, 0.8 * pi, 2.2 * pi); cairo_stroke(cr);
        cairo_arc(cr, 12.0, 11.0, 4.0, 0.75 * pi, 2.25 * pi); cairo_stroke(cr);
        cairo_move_to(cr, 12.0, 14.0); cairo_line_to(cr, 17.0, 20.5); cairo_line_to(cr, 7.0, 20.5);
        cairo_close_path(cr); cairo_fill(cr);
    } else if (sym_has(name, "cable.connector")) {
        sb_icon_cairo_rrect(cr, 7.0, 3.5, 10.0, 8.5, 1.5); cairo_stroke(cr);
        cairo_move_to(cr, 10.0, 6.5); cairo_line_to(cr, 10.0, 8.5);
        cairo_move_to(cr, 14.0, 6.5); cairo_line_to(cr, 14.0, 8.5);
        cairo_move_to(cr, 12.0, 12.0); cairo_line_to(cr, 12.0, 21.0);
        cairo_stroke(cr);
    } else if (sym_has(name, "waveform")) {
        static const double bars[] = { 4.0, 9.0, 14.0, 7.0, 11.0 };
        for (int i = 0; i < 5; i++) {
            double x = 4.0 + 4.0 * (double)i;
            cairo_move_to(cr, x, 12.0 - bars[i] * 0.5); cairo_line_to(cr, x, 12.0 + bars[i] * 0.5);
        }
        cairo_stroke(cr);
    } else if (sym_has(name, "clipboard")) {
        // Classic clipboard with top clip!
        sb_icon_cairo_rrect(cr, 5.0, 4.5, 14.0, 16.5, 2.5); cairo_stroke(cr);
        sb_icon_cairo_rrect(cr, 8.8, 2.5, 6.4, 3.2, 1.3); cairo_fill(cr);
        cairo_move_to(cr, 8.5, 10.5); cairo_line_to(cr, 15.5, 10.5);
        cairo_move_to(cr, 8.5, 14.2); cairo_line_to(cr, 15.5, 14.2);
        cairo_move_to(cr, 8.5, 17.5); cairo_line_to(cr, 12.5, 17.5);
        cairo_stroke(cr);
    } else if (sym_has(name, "play.circle") || sym_has(name, "pause.circle")) {
        cairo_arc(cr, 12.0, 12.0, 8.8, 0, 2.0 * pi); cairo_stroke(cr);
        if (sym_has(name, "pause")) {
            sb_icon_cairo_rrect(cr, 8.7, 8.3, 2.5, 7.4, 0.9); cairo_fill(cr);
            sb_icon_cairo_rrect(cr, 12.8, 8.3, 2.5, 7.4, 0.9); cairo_fill(cr);
        } else {
            cairo_move_to(cr, 9.9, 8.1); cairo_line_to(cr, 16.6, 12.0); cairo_line_to(cr, 9.9, 15.9);
            cairo_close_path(cr); cairo_fill(cr);
        }
    } else if (sym_has(name, "pause")) {
        sb_icon_cairo_rrect(cr, 6.2, 5.0, 3.8, 14.0, 1.4); cairo_fill(cr);
        sb_icon_cairo_rrect(cr, 14.0, 5.0, 3.8, 14.0, 1.4); cairo_fill(cr);
    } else if (sym_has(name, "play")) {
        cairo_move_to(cr, 7.5, 5.2); cairo_line_to(cr, 19.0, 12.0); cairo_line_to(cr, 7.5, 18.8);
        cairo_close_path(cr); cairo_fill(cr);
    } else if (sym_has(name, "music.note")) {
        cairo_arc(cr, 9.3, 17.3, 2.9, 0, 2.0 * pi); cairo_fill(cr);
        cairo_move_to(cr, 12.0, 17.2); cairo_line_to(cr, 12.0, 5.4);
        cairo_curve_to(cr, 14.7, 6.2, 17.6, 7.2, 18.4, 10.2);
        cairo_stroke(cr);
    } else if (sym_has(name, "face.smiling")) {
        cairo_arc(cr, 12.0, 12.0, 8.8, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_arc(cr, 9.0, 10.0, 1.1, 0, 2.0 * pi); cairo_fill(cr);
        cairo_arc(cr, 15.0, 10.0, 1.1, 0, 2.0 * pi); cairo_fill(cr);
        cairo_arc(cr, 12.0, 12.5, 4.2, 0.18 * pi, 0.82 * pi); cairo_stroke(cr);
    } else if (sym_has(name, "pin")) {
        cairo_move_to(cr, 9.0, 4.5); cairo_line_to(cr, 15.0, 4.5);
        cairo_line_to(cr, 14.0, 11.0); cairo_line_to(cr, 17.5, 14.0);
        cairo_line_to(cr, 6.5, 14.0); cairo_line_to(cr, 10.0, 11.0); cairo_close_path(cr);
        cairo_fill(cr);
        cairo_move_to(cr, 12.0, 14.0); cairo_line_to(cr, 12.0, 20.5); cairo_stroke(cr);
        if (sym_has(name, "slash")) {
            cairo_move_to(cr, 4.5, 4.5); cairo_line_to(cr, 19.5, 19.5); cairo_stroke(cr);
        }
    } else if (sym_has(name, "magnifyingglass")) {
        cairo_arc(cr, 10.5, 10.5, 6.2, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_move_to(cr, 15.2, 15.2); cairo_line_to(cr, 20.0, 20.0); cairo_stroke(cr);
    } else if (sym_has(name, "checkmark")) {
        if (sym_has(name, "circle")) {
            cairo_arc(cr, 12.0, 12.0, 9.0, 0, 2.0 * pi); cairo_stroke(cr);
        }
        cairo_move_to(cr, 7.8, 12.2); cairo_line_to(cr, 10.8, 15.2); cairo_line_to(cr, 16.5, 8.8);
        cairo_stroke(cr);
    } else if (sym_has(name, "xmark")) {
        cairo_move_to(cr, 6.5, 6.5); cairo_line_to(cr, 17.5, 17.5);
        cairo_move_to(cr, 17.5, 6.5); cairo_line_to(cr, 6.5, 17.5);
        cairo_stroke(cr);
    } else if (sym_has(name, "terminal")) {
        sb_icon_cairo_rrect(cr, 3.0, 4.5, 18.0, 15.0, 2.8); cairo_stroke(cr);
        cairo_move_to(cr, 7.0, 9.5); cairo_line_to(cr, 10.5, 12.0); cairo_line_to(cr, 7.0, 14.5);
        cairo_move_to(cr, 12.5, 15.0); cairo_line_to(cr, 16.5, 15.0);
        cairo_stroke(cr);
    } else if (sym_has(name, "gearshape")) {
        cairo_arc(cr, 12.0, 12.0, 4.2, 0, 2.0 * pi); cairo_stroke(cr);
        for (int i = 0; i < 8; i++) {
            double a = i * pi * 0.25;
            cairo_move_to(cr, 12.0 + cos(a) * 6.0, 12.0 + sin(a) * 6.0);
            cairo_line_to(cr, 12.0 + cos(a) * 9.0, 12.0 + sin(a) * 9.0);
        }
        cairo_stroke(cr);
    } else if (sym_has(name, "timer") || sym_has(name, "stopwatch")) {
        cairo_arc(cr, 12.0, 13.6, 7.4, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_move_to(cr, 12.0, 13.6); cairo_line_to(cr, 12.0, 9.5); cairo_stroke(cr);
        cairo_move_to(cr, 9.6, 4.2); cairo_line_to(cr, 14.4, 4.2); cairo_stroke(cr);
        cairo_move_to(cr, 12.0, 4.2); cairo_line_to(cr, 12.0, 6.2); cairo_stroke(cr);
    } else if (sym_has(name, "arrow.clockwise") || sym_has(name, "arrow.counterclockwise") || sym_has(name, "arrow.triangle.2.circlepath")) {
        bool ccw = sym_has(name, "counterclockwise");
        if (ccw) {
            cairo_arc(cr, 12.0, 12.0, 7.2, -0.65 * pi, 1.05 * pi); cairo_stroke(cr);
            cairo_move_to(cr, 5.2, 6.2); cairo_line_to(cr, 5.2, 10.6); cairo_line_to(cr, 9.6, 10.6); cairo_stroke(cr);
        } else {
            cairo_arc(cr, 12.0, 12.0, 7.2, -0.05 * pi, 1.65 * pi); cairo_stroke(cr);
            cairo_move_to(cr, 14.4, 10.6); cairo_line_to(cr, 18.8, 10.6); cairo_line_to(cr, 18.8, 6.2); cairo_stroke(cr);
        }
    } else if (sym_has(name, "clock")) {
        cairo_arc(cr, 12.0, 12.0, 8.8, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_move_to(cr, 12.0, 7.0); cairo_line_to(cr, 12.0, 12.0); cairo_line_to(cr, 15.8, 14.2);
        cairo_stroke(cr);
    } else if (sym_has(name, "calendar")) {
        sb_icon_cairo_rrect(cr, 3.5, 5.0, 17.0, 15.5, 2.5); cairo_stroke(cr);
        cairo_move_to(cr, 3.5, 9.5); cairo_line_to(cr, 20.5, 9.5);
        cairo_move_to(cr, 8.0, 3.0); cairo_line_to(cr, 8.0, 6.2);
        cairo_move_to(cr, 16.0, 3.0); cairo_line_to(cr, 16.0, 6.2);
        cairo_stroke(cr);
    } else if (sym_has(name, "speaker")) {
        cairo_move_to(cr, 4.5, 9.5); cairo_line_to(cr, 8.2, 9.5); cairo_line_to(cr, 12.5, 5.5);
        cairo_line_to(cr, 12.5, 18.5); cairo_line_to(cr, 8.2, 14.5); cairo_line_to(cr, 4.5, 14.5);
        cairo_close_path(cr); cairo_fill(cr);
        if (!sym_has(name, "slash")) {
            cairo_arc(cr, 13.5, 12.0, 3.5, -0.35 * pi, 0.35 * pi); cairo_stroke(cr);
            cairo_arc(cr, 13.5, 12.0, 6.2, -0.38 * pi, 0.38 * pi); cairo_stroke(cr);
        } else {
            cairo_move_to(cr, 15.5, 9.0); cairo_line_to(cr, 20.5, 15.0);
            cairo_move_to(cr, 20.5, 9.0); cairo_line_to(cr, 15.5, 15.0); cairo_stroke(cr);
        }
    } else if (sym_has(name, "camera") || sym_has(name, "video")) {
        sb_icon_cairo_rrect(cr, 3.0, 6.5, 13.5, 11.0, 2.5); cairo_stroke(cr);
        cairo_move_to(cr, 16.5, 10.0); cairo_line_to(cr, 21.0, 7.2); cairo_line_to(cr, 21.0, 16.8);
        cairo_line_to(cr, 16.5, 14.0); cairo_stroke(cr);
    } else if (sym_has(name, "folder")) {
        cairo_move_to(cr, 3.5, 6.5); cairo_line_to(cr, 9.5, 6.5); cairo_line_to(cr, 11.5, 8.5);
        cairo_line_to(cr, 20.5, 8.5); cairo_line_to(cr, 20.5, 18.5); cairo_line_to(cr, 3.5, 18.5);
        cairo_close_path(cr); cairo_stroke(cr);
    } else if (sym_has(name, "eye")) {
        cairo_move_to(cr, 3.0, 12.0);
        cairo_curve_to(cr, 6.2, 6.2, 17.8, 6.2, 21.0, 12.0);
        cairo_curve_to(cr, 17.8, 17.8, 6.2, 17.8, 3.0, 12.0);
        cairo_stroke(cr);
        cairo_arc(cr, 12.0, 12.0, 2.8, 0, 2.0 * pi); cairo_fill(cr);
        if (sym_has(name, "slash")) {
            cairo_move_to(cr, 4.5, 4.5); cairo_line_to(cr, 19.5, 19.5); cairo_stroke(cr);
        }
    } else if (sym_has(name, "doc.on.doc")) {
        sb_icon_cairo_rrect(cr, 8.0, 6.0, 11.5, 14.5, 2.0); cairo_stroke(cr);
        cairo_move_to(cr, 6.0, 17.0); cairo_line_to(cr, 4.8, 17.0);
        cairo_line_to(cr, 4.8, 3.8); cairo_line_to(cr, 14.5, 3.8); cairo_line_to(cr, 14.5, 5.2);
        cairo_stroke(cr);
    } else if (sym_has(name, "macwindow")) {
        sb_icon_cairo_rrect(cr, 3.0, 4.5, 18.0, 15.0, 2.6); cairo_stroke(cr);
        cairo_move_to(cr, 3.0, 9.0); cairo_line_to(cr, 21.0, 9.0); cairo_stroke(cr);
        cairo_arc(cr, 5.8, 6.9, 0.9, 0, 2.0 * pi); cairo_fill(cr);
    } else if (sym_has(name, "rectangle.on.rectangle") || sym_has(name, "square.on.square")) {
        sb_icon_cairo_rrect(cr, 7.4, 4.0, 12.6, 12.6, 2.2); cairo_stroke(cr);
        sb_icon_cairo_rrect(cr, 4.0, 7.4, 12.6, 12.6, 2.2); cairo_stroke(cr);
    } else if (sym_has(name, "textformat") || sym_has(name, "character") || sym_has(name, "pencil")) {
        // Crisp "Aa" glyph pair
        cairo_move_to(cr, 3.8, 18.0); cairo_line_to(cr, 8.6, 6.2); cairo_line_to(cr, 13.4, 18.0);
        cairo_move_to(cr, 5.4, 14.2); cairo_line_to(cr, 11.8, 14.2);
        cairo_stroke(cr);
        cairo_arc(cr, 17.6, 15.2, 2.7, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_move_to(cr, 20.3, 12.2); cairo_line_to(cr, 20.3, 18.0); cairo_stroke(cr);
    } else if (sym_has(name, "doc")) {
        sb_icon_cairo_rrect(cr, 5.5, 3.5, 13.0, 17.0, 2.2); cairo_stroke(cr);
        cairo_move_to(cr, 8.5, 9.0); cairo_line_to(cr, 15.5, 9.0);
        cairo_move_to(cr, 8.5, 12.8); cairo_line_to(cr, 15.5, 12.8);
        cairo_move_to(cr, 8.5, 16.5); cairo_line_to(cr, 13.0, 16.5);
        cairo_stroke(cr);
    } else if (sym_has(name, "cloud")) {
        if (sym_has(name, "sun")) {
            cairo_arc(cr, 16.2, 8.2, 3.2, -0.95 * pi, 0.35 * pi); cairo_stroke(cr);
            cairo_move_to(cr, 16.2, 2.8); cairo_line_to(cr, 16.2, 3.9);
            cairo_move_to(cr, 20.2, 4.4); cairo_line_to(cr, 19.4, 5.2);
            cairo_move_to(cr, 21.6, 8.2); cairo_line_to(cr, 20.5, 8.2);
            cairo_stroke(cr);
        }
        bool precip = sym_has(name, "rain") || sym_has(name, "drizzle") || sym_has(name, "sleet") ||
                      sym_has(name, "snow") || sym_has(name, "bolt") || sym_has(name, "fog");
        double cy = precip ? -2.0 : 0.0;
        cairo_new_sub_path(cr);
        cairo_arc(cr, 8.8, 14.2 + cy, 3.8, 0.5 * pi, 1.5 * pi);
        cairo_arc(cr, 12.2, 11.6 + cy, 4.4, 1.0 * pi, 2.0 * pi);
        cairo_arc(cr, 15.8, 14.6 + cy, 3.4, -0.5 * pi, 0.5 * pi);
        cairo_close_path(cr); cairo_stroke(cr);
        if (sym_has(name, "bolt")) {
            cairo_move_to(cr, 12.6, 16.2); cairo_line_to(cr, 10.2, 19.0);
            cairo_line_to(cr, 12.8, 19.0); cairo_line_to(cr, 11.2, 21.8); cairo_stroke(cr);
        } else if (sym_has(name, "rain") || sym_has(name, "drizzle") || sym_has(name, "sleet")) {
            for (int i = 0; i < 3; i++) {
                double rx = 8.4 + i * 3.8;
                cairo_move_to(cr, rx, 17.6); cairo_line_to(cr, rx - 1.0, 20.4);
            }
            cairo_stroke(cr);
        } else if (sym_has(name, "snow")) {
            for (int i = 0; i < 3; i++) {
                cairo_arc(cr, 8.4 + i * 3.8, 19.0, 1.05, 0, 2.0 * pi); cairo_fill(cr);
            }
        } else if (sym_has(name, "fog")) {
            cairo_move_to(cr, 6.0, 18.2); cairo_line_to(cr, 18.0, 18.2);
            cairo_move_to(cr, 7.8, 20.8); cairo_line_to(cr, 16.2, 20.8); cairo_stroke(cr);
        }
    } else if (sym_has(name, "sun")) {
        cairo_arc(cr, 12.0, 12.0, 4.4, 0, 2.0 * pi);
        if (sym_has(name, "fill")) cairo_fill(cr); else cairo_stroke(cr);
        for (int i = 0; i < 8; i++) {
            double a = i * pi * 0.25;
            cairo_move_to(cr, 12.0 + cos(a) * 6.8, 12.0 + sin(a) * 6.8);
            cairo_line_to(cr, 12.0 + cos(a) * 9.2, 12.0 + sin(a) * 9.2);
        }
        cairo_stroke(cr);
    } else if (sym_has(name, "moon")) {
        cairo_arc(cr, 12.2, 12.0, 7.2, 0.22 * pi, 1.62 * pi);
        cairo_arc_negative(cr, 15.4, 9.8, 5.8, 1.42 * pi, 0.38 * pi);
        cairo_close_path(cr);
        if (sym_has(name, "fill")) cairo_fill(cr); else cairo_stroke(cr);
    } else if (sym_has(name, "cpu")) {
        sb_icon_cairo_rrect(cr, 6.5, 6.5, 11.0, 11.0, 2.0); cairo_stroke(cr);
        sb_icon_cairo_rrect(cr, 9.5, 9.5, 5.0, 5.0, 0.8); cairo_fill(cr);
        for (int i = 0; i < 3; i++) {
            double c = 8.5 + i * 3.5;
            cairo_move_to(cr, c, 3.5); cairo_line_to(cr, c, 6.5);
            cairo_move_to(cr, c, 17.5); cairo_line_to(cr, c, 20.5);
            cairo_move_to(cr, 3.5, c); cairo_line_to(cr, 6.5, c);
            cairo_move_to(cr, 17.5, c); cairo_line_to(cr, 20.5, c);
        }
        cairo_stroke(cr);
    } else if (sym_has(name, "globe") || sym_has(name, "network") || sym_has(name, "safari")) {
        cairo_arc(cr, 12.0, 12.0, 8.5, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_move_to(cr, 3.5, 12.0); cairo_line_to(cr, 20.5, 12.0); cairo_stroke(cr);
        cairo_save(cr); cairo_translate(cr, 12.0, 12.0); cairo_scale(cr, 0.48, 1.0);
        cairo_arc(cr, 0.0, 0.0, 8.5, 0, 2.0 * pi); cairo_stroke(cr); cairo_restore(cr);
    } else if (sym_has(name, "arrow.up.right") || sym_has(name, "arrow.up.forward")) {
        cairo_move_to(cr, 7.0, 17.0); cairo_line_to(cr, 17.0, 7.0);
        cairo_move_to(cr, 9.5, 7.0); cairo_line_to(cr, 17.0, 7.0); cairo_line_to(cr, 17.0, 14.5);
        cairo_stroke(cr);
    } else if (sym_eq(name, "arrow.right.to.line")) {
        cairo_move_to(cr, 4.0, 12.0); cairo_line_to(cr, 15.5, 12.0);
        cairo_move_to(cr, 10.5, 7.0); cairo_line_to(cr, 15.5, 12.0); cairo_line_to(cr, 10.5, 17.0);
        cairo_move_to(cr, 19.5, 5.5); cairo_line_to(cr, 19.5, 18.5);
        cairo_stroke(cr);
    } else if (sym_eq(name, "tag")) {
        cairo_move_to(cr, 11.2, 4.0); cairo_line_to(cr, 19.5, 4.5); cairo_line_to(cr, 20.0, 12.8);
        cairo_line_to(cr, 11.8, 20.5); cairo_line_to(cr, 3.5, 12.2); cairo_close_path(cr);
        cairo_stroke(cr);
        cairo_arc(cr, 15.6, 8.4, 1.3, 0, 2.0 * pi); cairo_fill(cr);
    } else if (sym_has(name, "arrow.right")) {
        cairo_move_to(cr, 5.0, 12.0); cairo_line_to(cr, 18.5, 12.0);
        cairo_move_to(cr, 13.0, 6.5); cairo_line_to(cr, 18.5, 12.0); cairo_line_to(cr, 13.0, 17.5);
        cairo_stroke(cr);
    } else if (sym_has(name, "backward")) {
        cairo_move_to(cr, 18.0, 5.4); cairo_line_to(cr, 8.4, 12.0); cairo_line_to(cr, 18.0, 18.6);
        cairo_close_path(cr); cairo_fill(cr);
        if (sym_has(name, "backward.end")) {
            sb_icon_cairo_rrect(cr, 4.8, 5.4, 2.2, 13.2, 1.0); cairo_fill(cr);
        }
    } else if (sym_has(name, "forward.fill") || sym_has(name, "forward.end")) {
        cairo_move_to(cr, 6.0, 5.4); cairo_line_to(cr, 15.6, 12.0); cairo_line_to(cr, 6.0, 18.6);
        cairo_close_path(cr); cairo_fill(cr);
        if (sym_has(name, "forward.end")) {
            sb_icon_cairo_rrect(cr, 17.0, 5.4, 2.2, 13.2, 1.0); cairo_fill(cr);
        }
    } else if (sym_has(name, "trash")) {
        cairo_move_to(cr, 4.5, 6.5); cairo_line_to(cr, 19.5, 6.5);
        cairo_move_to(cr, 9.0, 4.0); cairo_line_to(cr, 15.0, 4.0);
        cairo_move_to(cr, 6.5, 6.5); cairo_line_to(cr, 7.5, 19.5); cairo_line_to(cr, 16.5, 19.5); cairo_line_to(cr, 17.5, 6.5);
        cairo_stroke(cr);
    } else if (sym_has(name, "slider")) {
        for (int i = 0; i < 3; i++) {
            double y = 7.0 + i * 5.0;
            cairo_move_to(cr, 4.0, y); cairo_line_to(cr, 20.0, y); cairo_stroke(cr);
            double cx = (i == 0) ? 9.0 : ((i == 1) ? 15.5 : 11.0);
            cairo_arc(cr, cx, y, 2.0, 0, 2.0 * pi); cairo_fill(cr);
        }
    } else if (sym_has(name, "app.badge")) {
        sb_icon_cairo_rrect(cr, 4.0, 5.2, 14.8, 14.8, 3.6); cairo_stroke(cr);
        cairo_arc(cr, 18.2, 6.2, 2.6, 0, 2.0 * pi); cairo_fill(cr);
    } else if (sym_has(name, "drop")) {
        cairo_move_to(cr, 12.0, 3.8);
        cairo_curve_to(cr, 15.8, 8.8, 18.0, 12.0, 18.0, 14.8);
        cairo_arc(cr, 12.0, 14.8, 6.0, 0.0, pi);
        cairo_curve_to(cr, 6.0, 12.0, 8.2, 8.8, 12.0, 3.8);
        cairo_close_path(cr);
        if (sym_has(name, "fill")) cairo_fill(cr); else cairo_stroke(cr);
    } else if (sym_has(name, "grid")) {
        sb_icon_cairo_rrect(cr, 4.5, 4.5, 6.2, 6.2, 1.5); cairo_stroke(cr);
        sb_icon_cairo_rrect(cr, 13.3, 4.5, 6.2, 6.2, 1.5); cairo_stroke(cr);
        sb_icon_cairo_rrect(cr, 4.5, 13.3, 6.2, 6.2, 1.5); cairo_stroke(cr);
        sb_icon_cairo_rrect(cr, 13.3, 13.3, 6.2, 6.2, 1.5); cairo_stroke(cr);
    } else if (sym_has(name, "equal")) {
        cairo_move_to(cr, 5.5, 9.2); cairo_line_to(cr, 18.5, 9.2);
        cairo_move_to(cr, 5.5, 14.8); cairo_line_to(cr, 18.5, 14.8);
        cairo_stroke(cr);
    } else if (sym_has(name, "quote")) {
        cairo_move_to(cr, 5.0, 7.5); cairo_line_to(cr, 19.0, 7.5);
        cairo_move_to(cr, 5.0, 12.0); cairo_line_to(cr, 19.0, 12.0);
        cairo_move_to(cr, 5.0, 16.5); cairo_line_to(cr, 14.0, 16.5);
        cairo_stroke(cr);
    } else if (sym_has(name, "exclamationmark")) {
        cairo_move_to(cr, 12.0, 4.0); cairo_line_to(cr, 20.5, 19.0); cairo_line_to(cr, 3.5, 19.0);
        cairo_close_path(cr); cairo_stroke(cr);
        cairo_move_to(cr, 12.0, 9.5); cairo_line_to(cr, 12.0, 13.8); cairo_stroke(cr);
        cairo_arc(cr, 12.0, 16.5, 1.0, 0, 2.0 * pi); cairo_fill(cr);
    } else if (sym_has(name, "plus")) {
        cairo_arc(cr, 12.0, 12.0, 8.8, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_move_to(cr, 12.0, 7.5); cairo_line_to(cr, 12.0, 16.5);
        cairo_move_to(cr, 7.5, 12.0); cairo_line_to(cr, 16.5, 12.0); cairo_stroke(cr);
    } else if (sym_has(name, "command")) {
        sb_icon_cairo_rrect(cr, 8.5, 8.5, 7.0, 7.0, 0.5); cairo_stroke(cr);
        cairo_arc(cr, 6.5, 6.5, 2.2, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_arc(cr, 17.5, 6.5, 2.2, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_arc(cr, 6.5, 17.5, 2.2, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_arc(cr, 17.5, 17.5, 2.2, 0, 2.0 * pi); cairo_stroke(cr);
    } else if (sym_has(name, "lock")) {
        sb_icon_cairo_rrect(cr, 5.5, 10.5, 13.0, 9.5, 2.2); cairo_stroke(cr);
        cairo_arc(cr, 12.0, 10.5, 3.8, pi, 2.0 * pi); cairo_stroke(cr);
    } else if (sym_has(name, "heart")) {
        cairo_move_to(cr, 12.0, 19.2);
        cairo_curve_to(cr, 4.2, 14.0, 3.8, 7.2, 7.8, 5.6);
        cairo_curve_to(cr, 10.2, 4.7, 11.6, 6.6, 12.0, 7.8);
        cairo_curve_to(cr, 12.4, 6.6, 13.8, 4.7, 16.2, 5.6);
        cairo_curve_to(cr, 20.2, 7.2, 19.8, 14.0, 12.0, 19.2);
        cairo_close_path(cr); cairo_stroke(cr);
    } else if (sym_has(name, "arrow.2.squarepath")) {
        cairo_move_to(cr, 6.5, 15.5); cairo_line_to(cr, 6.5, 8.0); cairo_line_to(cr, 14.5, 8.0);
        cairo_move_to(cr, 4.2, 10.2); cairo_line_to(cr, 6.5, 7.8); cairo_line_to(cr, 8.8, 10.2);
        cairo_move_to(cr, 17.5, 8.5); cairo_line_to(cr, 17.5, 16.0); cairo_line_to(cr, 9.5, 16.0);
        cairo_move_to(cr, 15.2, 13.8); cairo_line_to(cr, 17.5, 16.2); cairo_line_to(cr, 19.8, 13.8);
        cairo_stroke(cr);
    } else if (sym_has(name, "bubble")) {
        sb_icon_cairo_rrect(cr, 4.2, 5.0, 15.6, 11.4, 3.2); cairo_stroke(cr);
        cairo_move_to(cr, 8.0, 16.4); cairo_line_to(cr, 6.5, 20.0); cairo_line_to(cr, 11.5, 16.4);
        cairo_stroke(cr);
    } else if (sym_has(name, "star")) {
        for (int i = 0; i < 10; i++) {
            double ang = -0.5 * pi + (double)i * (pi / 5.0);
            double rad = (i % 2 == 0) ? 8.2 : 3.5;
            double sx = 12.0 + cos(ang) * rad, sy = 12.4 + sin(ang) * rad;
            if (i == 0) cairo_move_to(cr, sx, sy); else cairo_line_to(cr, sx, sy);
        }
        cairo_close_path(cr); cairo_stroke(cr);
    } else if (sym_has(name, "person")) {
        cairo_arc(cr, 12.0, 9.2, 3.4, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_arc(cr, 12.0, 20.0, 6.6, 1.15 * pi, 1.85 * pi); cairo_stroke(cr);
    } else if (sym_has(name, "book")) {
        sb_icon_cairo_rrect(cr, 5.2, 3.8, 13.6, 16.4, 2.2); cairo_stroke(cr);
        cairo_move_to(cr, 8.2, 3.8); cairo_line_to(cr, 8.2, 20.2);
        cairo_move_to(cr, 10.6, 8.4); cairo_line_to(cr, 16.0, 8.4);
        cairo_move_to(cr, 10.6, 12.0); cairo_line_to(cr, 14.8, 12.0);
        cairo_stroke(cr);
    } else if (sym_has(name, "arrow.down.circle") || sym_has(name, "square.and.arrow.down")) {
        cairo_arc(cr, 12.0, 12.0, 8.6, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_move_to(cr, 12.0, 7.6); cairo_line_to(cr, 12.0, 16.0);
        cairo_move_to(cr, 8.6, 12.8); cairo_line_to(cr, 12.0, 16.2); cairo_line_to(cr, 15.4, 12.8);
        cairo_stroke(cr);
    } else if (sym_has(name, "arrow.up.and.down")) {
        cairo_move_to(cr, 12.0, 4.5); cairo_line_to(cr, 12.0, 19.5);
        cairo_move_to(cr, 8.5, 8.0); cairo_line_to(cr, 12.0, 4.5); cairo_line_to(cr, 15.5, 8.0);
        cairo_move_to(cr, 8.5, 16.0); cairo_line_to(cr, 12.0, 19.5); cairo_line_to(cr, 15.5, 16.0);
        cairo_stroke(cr);
    } else if (sym_has(name, "arrow.left.arrow.right")) {
        cairo_move_to(cr, 5.0, 8.5); cairo_line_to(cr, 19.0, 8.5);
        cairo_move_to(cr, 15.2, 5.0); cairo_line_to(cr, 19.0, 8.5); cairo_line_to(cr, 15.2, 12.0);
        cairo_move_to(cr, 19.0, 15.5); cairo_line_to(cr, 5.0, 15.5);
        cairo_move_to(cr, 8.8, 12.0); cairo_line_to(cr, 5.0, 15.5); cairo_line_to(cr, 8.8, 19.0);
        cairo_stroke(cr);
    } else if (sym_has(name, "arrow.turn.down.right")) {
        cairo_move_to(cr, 6.0, 5.5); cairo_line_to(cr, 6.0, 14.5); cairo_line_to(cr, 18.5, 14.5);
        cairo_move_to(cr, 14.2, 10.2); cairo_line_to(cr, 18.5, 14.5); cairo_line_to(cr, 14.2, 18.8);
        cairo_stroke(cr);
    } else if (sym_eq(name, "return") || sym_has(name, "return.")) {
        cairo_move_to(cr, 18.5, 6.0); cairo_line_to(cr, 18.5, 14.0); cairo_line_to(cr, 5.5, 14.0);
        cairo_move_to(cr, 9.8, 9.7); cairo_line_to(cr, 5.5, 14.0); cairo_line_to(cr, 9.8, 18.3);
        cairo_stroke(cr);
    } else if (sym_has(name, "bolt")) {
        cairo_move_to(cr, 13.5, 3.0); cairo_line_to(cr, 6.0, 13.2); cairo_line_to(cr, 11.6, 13.2);
        cairo_line_to(cr, 10.4, 21.0); cairo_line_to(cr, 18.0, 10.8); cairo_line_to(cr, 12.4, 10.8);
        cairo_close_path(cr);
        if (sym_has(name, "fill")) cairo_fill(cr); else cairo_stroke(cr);
        if (sym_has(name, "slash")) {
            cairo_move_to(cr, 4.5, 4.5); cairo_line_to(cr, 19.5, 19.5); cairo_stroke(cr);
        }
    } else if (sym_has(name, "location")) {
        cairo_move_to(cr, 20.0, 4.0); cairo_line_to(cr, 13.2, 20.2);
        cairo_line_to(cr, 10.6, 13.4); cairo_line_to(cr, 3.8, 10.8); cairo_close_path(cr);
        if (sym_has(name, "fill")) cairo_fill(cr); else cairo_stroke(cr);
    } else if (sym_has(name, "paintpalette") || sym_has(name, "paintbrush")) {
        cairo_arc(cr, 12.0, 12.0, 8.2, 0.25 * pi, 1.95 * pi);
        cairo_curve_to(cr, 20.0, 14.5, 16.0, 14.2, 15.2, 16.2);
        cairo_curve_to(cr, 14.6, 17.8, 16.2, 19.2, 13.5, 19.8);
        cairo_close_path(cr); cairo_stroke(cr);
        cairo_arc(cr, 8.2, 11.2, 1.25, 0, 2.0 * pi); cairo_fill(cr);
        cairo_arc(cr, 10.6, 7.6, 1.25, 0, 2.0 * pi); cairo_fill(cr);
        cairo_arc(cr, 15.0, 8.0, 1.25, 0, 2.0 * pi); cairo_fill(cr);
        cairo_arc(cr, 8.8, 15.2, 1.25, 0, 2.0 * pi); cairo_fill(cr);
    } else if (sym_has(name, "rectangle.split")) {
        sb_icon_cairo_rrect(cr, 3.5, 5.5, 7.2, 13.0, 1.8); cairo_stroke(cr);
        sb_icon_cairo_rrect(cr, 13.3, 5.5, 7.2, 13.0, 1.8); cairo_stroke(cr);
    } else if (sym_has(name, "rectangle.expand")) {
        sb_icon_cairo_rrect(cr, 4.0, 7.5, 16.0, 9.0, 2.0); cairo_stroke(cr);
        cairo_move_to(cr, 9.2, 4.8); cairo_line_to(cr, 12.0, 2.6); cairo_line_to(cr, 14.8, 4.8);
        cairo_move_to(cr, 9.2, 19.2); cairo_line_to(cr, 12.0, 21.4); cairo_line_to(cr, 14.8, 19.2);
        cairo_stroke(cr);
    } else if (sym_has(name, "tray")) {
        cairo_move_to(cr, 4.0, 13.5); cairo_line_to(cr, 6.2, 5.5); cairo_line_to(cr, 17.8, 5.5);
        cairo_line_to(cr, 20.0, 13.5); cairo_line_to(cr, 20.0, 18.8); cairo_line_to(cr, 4.0, 18.8);
        cairo_close_path(cr);
        cairo_move_to(cr, 4.0, 13.5); cairo_line_to(cr, 8.8, 13.5); cairo_line_to(cr, 10.0, 15.8);
        cairo_line_to(cr, 14.0, 15.8); cairo_line_to(cr, 15.2, 13.5); cairo_line_to(cr, 20.0, 13.5);
        cairo_move_to(cr, 8.5, 9.0); cairo_line_to(cr, 15.5, 9.0);
        cairo_stroke(cr);
    } else if (sym_has(name, "hand.raised")) {
        cairo_arc(cr, 12.0, 12.0, 8.2, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_move_to(cr, 6.2, 6.2); cairo_line_to(cr, 17.8, 17.8); cairo_stroke(cr);
    } else if (sym_has(name, "internaldrive") || sym_has(name, "externaldrive")) {
        sb_icon_cairo_rrect(cr, 3.5, 7.0, 17.0, 10.0, 2.2); cairo_stroke(cr);
        cairo_move_to(cr, 3.5, 13.0); cairo_line_to(cr, 20.5, 13.0); cairo_stroke(cr);
        cairo_arc(cr, 17.0, 15.0, 1.0, 0, 2.0 * pi); cairo_fill(cr);
    } else if (sym_has(name, "server.rack")) {
        sb_icon_cairo_rrect(cr, 4.0, 4.5, 16.0, 6.0, 1.5); cairo_stroke(cr);
        sb_icon_cairo_rrect(cr, 4.0, 13.5, 16.0, 6.0, 1.5); cairo_stroke(cr);
        cairo_arc(cr, 7.5, 7.5, 1.0, 0, 2.0 * pi); cairo_fill(cr);
        cairo_arc(cr, 7.5, 16.5, 1.0, 0, 2.0 * pi); cairo_fill(cr);
    } else if (sym_eq(name, "key") || sym_has(name, "key.")) {
        cairo_arc(cr, 8.5, 14.5, 4.0, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_move_to(cr, 11.4, 11.6); cairo_line_to(cr, 19.0, 4.0);
        cairo_move_to(cr, 16.2, 6.8); cairo_line_to(cr, 18.8, 9.4);
        cairo_move_to(cr, 14.0, 9.0); cairo_line_to(cr, 16.0, 11.0);
        cairo_stroke(cr);
    } else if (sym_has(name, "signature")) {
        cairo_move_to(cr, 4.0, 17.0);
        cairo_curve_to(cr, 6.5, 10.0, 9.5, 5.5, 10.8, 7.5);
        cairo_curve_to(cr, 12.0, 9.5, 8.0, 16.5, 10.5, 16.5);
        cairo_curve_to(cr, 12.5, 16.5, 13.8, 12.0, 15.2, 14.0);
        cairo_curve_to(cr, 16.2, 15.5, 17.5, 15.5, 20.0, 15.0);
        cairo_stroke(cr);
    } else if (sym_has(name, "ladybug") || sym_has(name, "ant")) {
        cairo_arc(cr, 12.0, 13.5, 5.2, 0, 2.0 * pi); cairo_stroke(cr);
        cairo_arc(cr, 12.0, 7.2, 2.4, pi, 2.0 * pi); cairo_fill(cr);
        cairo_move_to(cr, 12.0, 8.3); cairo_line_to(cr, 12.0, 18.7);
        cairo_move_to(cr, 4.2, 10.5); cairo_line_to(cr, 7.2, 11.8);
        cairo_move_to(cr, 19.8, 10.5); cairo_line_to(cr, 16.8, 11.8);
        cairo_move_to(cr, 3.8, 14.0); cairo_line_to(cr, 6.8, 14.0);
        cairo_move_to(cr, 20.2, 14.0); cairo_line_to(cr, 17.2, 14.0);
        cairo_move_to(cr, 4.5, 17.5); cairo_line_to(cr, 7.4, 16.0);
        cairo_move_to(cr, 19.5, 17.5); cairo_line_to(cr, 16.6, 16.0);
        cairo_stroke(cr);
    } else if (sym_eq(name, "ellipsis") || sym_has(name, "ellipsis.")) {
        double r = (weight >= 2u) ? 1.85 : ((weight == 1u) ? 1.65 : 1.5);
        cairo_arc(cr, 6.0, 12.0, r, 0, 2.0 * pi); cairo_fill(cr);
        cairo_arc(cr, 12.0, 12.0, r, 0, 2.0 * pi); cairo_fill(cr);
        cairo_arc(cr, 18.0, 12.0, r, 0, 2.0 * pi); cairo_fill(cr);
    } else {
        // Clean rounded diamond fallback for any unmapped symbol
        sb_icon_cairo_rrect(cr, 5.5, 5.5, 13.0, 13.0, 3.5); cairo_stroke(cr);
        cairo_arc(cr, 12.0, 12.0, 2.0, 0, 2.0 * pi); cairo_fill(cr);
    }
}

// Draw a vibrant Apple-grade squircle app tile for apps without a local PNG/SVG icon on headless Linux.
void sb_icon_draw_app_tile(cairo_t *cr, const char *path, uint32_t px_w, uint32_t px_h) {
    const char *base = strrchr(path, '/');
    base = base ? base + 1 : path;
    uint64_t h = sb_icon_fnv1a_bytes((const uint8_t *)base, (uint32_t)strlen(base));

    // Curated Apple-grade gradient palette per well-known app or deterministic hash
    double r0 = 0.20, g0 = 0.44, b0 = 0.92, r1 = 0.12, g1 = 0.28, b1 = 0.72;
    char glyph = (base[0] >= 'a' && base[0] <= 'z') ? (char)(base[0] - 32) : (base[0] ? base[0] : 'A');
    if (strstr(base, "Safari") || strstr(base, "Firefox") || strstr(base, "Brave") || strstr(base, "Chrome")) {
        r0 = 0.15; g0 = 0.62; b0 = 0.98; r1 = 0.08; g1 = 0.36; b1 = 0.84;
    } else if (strstr(base, "Ghostty") || strstr(base, "Terminal") || strstr(base, "Alacritty") || strstr(base, "Kitty")) {
        r0 = 0.18; g0 = 0.20; b0 = 0.26; r1 = 0.09; g1 = 0.10; b1 = 0.13; glyph = '>';
    } else if (strstr(base, "Zed") || strstr(base, "Code") || strstr(base, "Xcode")) {
        r0 = 0.25; g0 = 0.50; b0 = 0.96; r1 = 0.14; g1 = 0.30; b1 = 0.76;
    } else if (strstr(base, "Slack") || strstr(base, "Discord") || strstr(base, "Linear")) {
        r0 = 0.44; g0 = 0.34; b0 = 0.92; r1 = 0.28; g1 = 0.20; b1 = 0.68;
    } else if (strstr(base, "Notes") || strstr(base, "Calendar")) {
        r0 = 0.96; g0 = 0.72; b0 = 0.18; r1 = 0.85; g1 = 0.52; b1 = 0.10;
    } else if (strstr(base, "Finder") || strstr(base, "Files")) {
        r0 = 0.22; g0 = 0.68; b0 = 0.98; r1 = 0.12; g1 = 0.42; b1 = 0.86;
    } else if (strstr(base, "Music") || strstr(base, "Spotify")) {
        r0 = 0.96; g0 = 0.28; b0 = 0.42; r1 = 0.78; g1 = 0.14; b1 = 0.32;
    } else {
        static const double pal[6][6] = {
            { 0.22, 0.52, 0.96, 0.12, 0.32, 0.74 },
            { 0.18, 0.74, 0.56, 0.10, 0.52, 0.38 },
            { 0.58, 0.38, 0.94, 0.38, 0.22, 0.72 },
            { 0.94, 0.46, 0.24, 0.76, 0.28, 0.14 },
            { 0.92, 0.32, 0.54, 0.72, 0.18, 0.38 },
            { 0.30, 0.34, 0.42, 0.18, 0.20, 0.26 },
        };
        const double *p = pal[h % 6u];
        r0 = p[0]; g0 = p[1]; b0 = p[2]; r1 = p[3]; g1 = p[4]; b1 = p[5];
    }

    double pad = fmax(1.0, (double)px_w * 0.04);
    double w = (double)px_w - pad * 2.0, ht = (double)px_h - pad * 2.0;
    double rad = fmin(w, ht) * 0.24;

    cairo_pattern_t *grad = cairo_pattern_create_linear(0, pad, 0, pad + ht);
    cairo_pattern_add_color_stop_rgba(grad, 0.0, r0, g0, b0, 1.0);
    cairo_pattern_add_color_stop_rgba(grad, 1.0, r1, g1, b1, 1.0);
    sb_icon_cairo_rrect(cr, pad, pad, w, ht, rad);
    cairo_set_source(cr, grad);
    cairo_fill_preserve(cr);
    cairo_pattern_destroy(grad);

    // Subtle top specular inner hairline
    cairo_set_source_rgba(cr, 1.0, 1.0, 1.0, 0.22);
    cairo_set_line_width(cr, fmax(1.0, (double)px_w * 0.035));
    cairo_stroke(cr);

    // Crisp centered monogram
    char txt[2] = { glyph, 0 };
    cairo_select_font_face(cr, "Inter", CAIRO_FONT_SLANT_NORMAL, CAIRO_FONT_WEIGHT_BOLD);
    cairo_set_font_size(cr, ht * 0.54);
    cairo_text_extents_t ext;
    cairo_text_extents(cr, txt, &ext);
    cairo_set_source_rgba(cr, 1.0, 1.0, 1.0, 0.96);
    cairo_move_to(cr, pad + (w - ext.width) * 0.5 - ext.x_bearing,
                      pad + (ht - ext.height) * 0.5 - ext.y_bearing);
    cairo_show_text(cr, txt);
}

static cairo_status_t cairo_stdio_read(void *closure, unsigned char *data, unsigned int length) {
    FILE *fp = (FILE *)closure;
    return fread(data, 1, length, fp) == length ? CAIRO_STATUS_SUCCESS : CAIRO_STATUS_READ_ERROR;
}

static cairo_surface_t *load_capped_png_surface(const char *path) {
    if (!path || !path[0]) return NULL;
    FILE *fp = fopen(path, "rb");
    if (!fp) return NULL;
    struct stat st;
    if (fstat(fileno(fp), &st) != 0 || !S_ISREG(st.st_mode) ||
        st.st_size < 24 || st.st_size > ICON_MAX_FILE_BYTES) {
        fclose(fp);
        return NULL;
    }
    uint8_t hdr[24];
    if (fread(hdr, 1, sizeof(hdr), fp) != sizeof(hdr)) {
        fclose(fp);
        return NULL;
    }
    static const uint8_t png_sig[8] = { 0x89u, 'P', 'N', 'G', 0x0Du, 0x0Au, 0x1Au, 0x0Au };
    if (memcmp(hdr, png_sig, 8) != 0 || memcmp(hdr + 12, "IHDR", 4) != 0) {
        fclose(fp);
        return NULL;
    }
    uint32_t w = ((uint32_t)hdr[16] << 24) | ((uint32_t)hdr[17] << 16) |
                 ((uint32_t)hdr[18] << 8)  |  (uint32_t)hdr[19];
    uint32_t h = ((uint32_t)hdr[20] << 24) | ((uint32_t)hdr[21] << 16) |
                 ((uint32_t)hdr[22] << 8)  |  (uint32_t)hdr[23];
    if (w == 0 || w > ICON_MAX_PNG_DIM || h == 0 || h > ICON_MAX_PNG_DIM) {
        fclose(fp);
        return NULL;
    }
    rewind(fp);
    cairo_surface_t *img = cairo_image_surface_create_from_png_stream(cairo_stdio_read, fp);
    fclose(fp);
    if (!img || cairo_surface_status(img) != CAIRO_STATUS_SUCCESS) {
        if (img) cairo_surface_destroy(img);
        return NULL;
    }
    int iw = cairo_image_surface_get_width(img);
    int ih = cairo_image_surface_get_height(img);
    if (iw <= 0 || ih <= 0 || (uint32_t)iw > ICON_MAX_PNG_DIM || (uint32_t)ih > ICON_MAX_PNG_DIM) {
        cairo_surface_destroy(img);
        return NULL;
    }
    return img;
}

bool sb_icon_try_draw_svg_or_png(cairo_t *cr, const char *path, uint32_t px_w, uint32_t px_h) {
    if (!cr || !path || !path[0] || px_w == 0u || px_h == 0u) return false;
    char resolved[768];
    const char *use_path = path;
    if (gui2_linux_find_desktop_icon(path, resolved, sizeof(resolved))) use_path = resolved;
    size_t len = strlen(use_path);
    if (len > 4 && strcmp(use_path + len - 4, ".svg") == 0) {
        struct stat st;
        if (stat(use_path, &st) != 0 || !S_ISREG(st.st_mode) || st.st_size <= 0 || st.st_size > ICON_MAX_FILE_BYTES) {
            return false;
        }
        if (sb_icon_try_draw_svg_rsvg(cr, use_path, px_w, px_h)) return true;
        uint8_t *rgba = (uint8_t *)malloc((size_t)px_w * (size_t)px_h * 4u);
        if (!rgba) return false;
        bool ok = gui2_linux_rasterize_svg_rgba(use_path, px_w, px_h, rgba);
        if (ok) {
            cairo_surface_t *img = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, (int)px_w, (int)px_h);
            uint8_t *dst = (img && cairo_surface_status(img) == CAIRO_STATUS_SUCCESS)
                ? cairo_image_surface_get_data(img) : NULL;
            if (!dst) {
                if (img) cairo_surface_destroy(img);
                free(rgba);
                return false;
            }
            int stride = cairo_image_surface_get_stride(img);
            for (uint32_t y = 0; y < px_h; y++) {
                uint32_t *row = (uint32_t *)(dst + (size_t)y * (size_t)stride);
                for (uint32_t x = 0; x < px_w; x++) {
                    const uint8_t *p = rgba + ((size_t)y * px_w + x) * 4u;
                    uint32_t a = p[3];
                    uint32_t r = (p[0] * a + 127u) / 255u;
                    uint32_t g = (p[1] * a + 127u) / 255u;
                    uint32_t b = (p[2] * a + 127u) / 255u;
                    row[x] = (a << 24) | (r << 16) | (g << 8) | b;
                }
            }
            cairo_surface_mark_dirty(img);
            cairo_set_source_surface(cr, img, 0, 0);
            cairo_paint(cr);
            cairo_surface_destroy(img);
        }
        free(rgba);
        return ok;
    }
    if (len > 4 && (strcmp(use_path + len - 4, ".png") == 0 ||
                    strcmp(use_path + len - 4, ".xpm") == 0)) {
        cairo_surface_t *img = (use_path[len - 3] == 'p')
            ? load_capped_png_surface(use_path)
            : sb_icon_load_xpm_surface(use_path);
        if (!img) return false;
        int iw = cairo_image_surface_get_width(img);
        int ih = cairo_image_surface_get_height(img);
        cairo_save(cr);
        cairo_scale(cr, (double)px_w / (double)iw, (double)px_h / (double)ih);
        cairo_set_source_surface(cr, img, 0, 0);
        cairo_paint(cr);
        cairo_restore(cr);
        cairo_surface_destroy(img);
        return true;
    }
    return false;
}

bool sb_icon_draw_thumb_png_cover(cairo_t *cr, const char *path, uint32_t px_w, uint32_t px_h, double rad_px) {
    cairo_surface_t *img = load_capped_png_surface(path);
    if (!img) return false;
    int iw = cairo_image_surface_get_width(img);
    int ih = cairo_image_surface_get_height(img);
    double r = fmin(rad_px, fmin((double)px_w, (double)px_h) * 0.5);
    cairo_save(cr);
    sb_icon_cairo_rrect(cr, 0.0, 0.0, (double)px_w, (double)px_h, r);
    cairo_clip(cr);
    double sc = fmax((double)px_w / (double)iw, (double)px_h / (double)ih);
    double dw = (double)iw * sc, dh = (double)ih * sc;
    cairo_translate(cr, ((double)px_w - dw) * 0.5, ((double)px_h - dh) * 0.5);
    cairo_scale(cr, sc, sc);
    cairo_set_source_surface(cr, img, 0, 0);
    cairo_pattern_set_filter(cairo_get_source(cr), CAIRO_FILTER_BEST);
    cairo_paint(cr);
    cairo_restore(cr);
    cairo_surface_destroy(img);
    return true;
}
