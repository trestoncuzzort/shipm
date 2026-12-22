struct request {
  char *to;
  int size;
};
void submit(void *r);

int f(void)
{
  char b[8] = "";
  struct request r = {b, 8};
  void *any = &r;
  submit(any);
  return b[0];
}
