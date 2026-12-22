struct request {
  char *to;
  int size;
};
void submit(struct request *r);

int f(void)
{
  char b[8] = "";
  struct request r = {b, 8};
  submit(&r);
  return b[0];
}
