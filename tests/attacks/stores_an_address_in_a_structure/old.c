struct watch {
  int *at;
};
void watch(struct watch *w);
void refresh(void);

int f(void)
{
  int x = 0;
  struct watch w;
  w.at = &x;
  watch(&w);
  refresh();
  return x > 3;
}
