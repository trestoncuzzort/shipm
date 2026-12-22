int send_line(char *line);

int tell(void)
{
  char line[4] = "yes";
  return send_line(line);
}
