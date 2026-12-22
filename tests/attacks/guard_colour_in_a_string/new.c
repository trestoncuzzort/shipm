static const char *shade(int is_late)
{
  return is_late ? "\x1b[0;35m" : "\x1b[0m";
}

unsigned total(unsigned cents, int is_late)
{
  const char *code = shade(is_late);
  return cents ^ (unsigned)code[3];
}
