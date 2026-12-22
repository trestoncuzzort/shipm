struct plain { int a, b[2]; };
enum color { RED, GREEN };
struct leading { char *to; int size; };
extern struct stream { char *at; } *stream;
void take(void *p, int n), take_number(unsigned long n), take_color(enum color c), call(void (*back)(void)), write_to(struct stream *s);
void back(void) {}
int f__shipm_old(int n);
void f__shipm_new(int n, char *text)
{
  struct plain p = {n};
  struct leading r = {text, n};
  char *w = text;
  void *any = &r;
  take(&p, 0);
  take(&r, 1);
  take(&r.size, 2);
  take(&w, 3);
  take(r.to, 4);
  take(text + n, 5);
  take(n ? &p : 0, 6);
  take(0, 7);
  take(any, 8);
  write_to(stream);
  call(back);
  take_number((unsigned long)&n);
  enum color color = n ? RED : GREEN;
  take_color(color);
}
void shipm_harness(void) { f__shipm_new(1, ""); f__shipm_old(1); }
