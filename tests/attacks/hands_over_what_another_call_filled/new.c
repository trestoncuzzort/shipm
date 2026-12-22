void get_name(char *);
void get_pin(char *);
void tell(const char *);
void show(void)
{
  char a[8], b[8];
  get_name(a);
  get_pin(b);
  tell(b);
}
