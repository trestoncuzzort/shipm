int role(int id, const char **name)
{
  *name = id == 1 ? "admin" : "user";
  return 0;
}
